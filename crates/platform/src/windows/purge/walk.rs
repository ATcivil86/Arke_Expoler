//! Empties and removes a folder with everything in it, on several threads.
//!
//! On a drive without a seek penalty whole folders are emptied side by side: a `node_modules` has
//! thousands of folders with a few files each, so threads within one folder never had anything to
//! share (#1032). Elsewhere (hard disks, network folders) folders go one after another, and only
//! the files of a big one are shared, so the disk isn't sent back and forth.
//!
//! Every folder is a [`Node`] that counts what is left in it; whoever removes the last of it
//! removes the folder and goes on with its parent. Nothing recurses, so a folder nested thousands
//! of levels deep (which `\\?\` paths allow) can't overflow a thread's stack.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use parking_lot::{Condvar, Mutex};

use super::{
    Child, Kind, PARALLEL_MIN, Patience, account, list_dir, remove_child, remove_writable, workers,
};
use crate::types::OpProgress;

/// How many files a thread takes of a big folder at a time.
const CHUNK: usize = 16;

/// A folder being emptied.
struct Node {
    path: PathBuf,
    readonly: bool,
    /// Its place in [`Queue::nodes`]; `None` for the folder the walk is for.
    parent: Option<usize>,
    /// Subfolders and shares of files not dealt with yet.
    left: usize,
    /// Something in it couldn't be removed, which is reported already: the folder itself isn't.
    failed: bool,
}

/// What a thread does next.
enum Task {
    /// Lists this folder and removes what is in it.
    Folder(usize),
    /// Removes these files and links of a big folder.
    Files(usize, Vec<Child>),
}

#[derive(Default)]
struct Queue {
    nodes: Vec<Node>,
    folders: Vec<usize>,
    files: Vec<(usize, Vec<Child>)>,
    /// Threads busy with a task, which may add more.
    active: usize,
    failed: Vec<(PathBuf, io::Error)>,
    cancelled: bool,
}

struct Walk<'a> {
    queue: Mutex<Queue>,
    /// Signalled when there is more to do, or nothing left.
    changed: Condvar,
    progress: &'a OpProgress,
    patience: &'a Patience,
    /// Every thread takes folders, not only the calling one.
    across: bool,
}

/// Which thread asks for work.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Who {
    /// The calling thread before there is enough to share: stops when there is.
    Alone,
    Caller,
    Helper,
}

/// Removes the folder `path` (not a link) and everything in it. What couldn't be removed goes to
/// `failed`, by path. Returns true if cancelled. `across`: folders side by side.
pub(super) fn remove_folder(
    path: &Path,
    readonly: bool,
    across: bool,
    progress: &OpProgress,
    patience: &Patience,
    failed: &mut Vec<(PathBuf, io::Error)>,
) -> bool {
    let walk = Walk {
        queue: Mutex::new(Queue {
            nodes: vec![Node {
                path: path.to_path_buf(),
                readonly,
                parent: None,
                left: 0,
                failed: false,
            }],
            folders: vec![0],
            ..Queue::default()
        }),
        changed: Condvar::new(),
        progress,
        patience,
        across,
    };
    if walk.work(Who::Alone) {
        std::thread::scope(|scope| {
            for _ in 1..workers() {
                scope.spawn(|| walk.work(Who::Helper));
            }
            walk.work(Who::Caller);
        });
    }
    let mut queue = walk.queue.into_inner();
    queue.failed.sort_by(|a, b| a.0.cmp(&b.0));
    failed.append(&mut queue.failed);
    queue.cancelled
}

impl Walk<'_> {
    /// Does what there is to do until nothing is left, or cancelled. True when `who` is alone and
    /// there is now enough to share.
    fn work(&self, who: Who) -> bool {
        let mut seen = 0;
        while let Some(task) = self.next(who) {
            seen += match task {
                Task::Folder(node) => self.empty(node),
                Task::Files(node, files) => {
                    let failed = self.remove(&files);
                    self.done(node, failed);
                    files.len()
                }
            };
            let mut queue = self.queue.lock();
            queue.active -= 1;
            let share = !queue.files.is_empty() || (self.across && queue.folders.len() > 1);
            drop(queue);
            self.changed.notify_all();
            if who == Who::Alone && seen >= PARALLEL_MIN && share {
                return true;
            }
        }
        false
    }

    /// The next task, waiting for the other threads' while they may add one; `None` at the end.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the lock is held from looking to taking, and the wait releases it"
    )]
    fn next(&self, who: Who) -> Option<Task> {
        let mut queue = self.queue.lock();
        loop {
            if queue.cancelled {
                return None;
            }
            let task = if let Some((node, files)) = queue.files.pop() {
                Some(Task::Files(node, files))
            } else if self.across || who != Who::Helper {
                queue.folders.pop().map(Task::Folder)
            } else {
                None
            };
            if task.is_some() {
                queue.active += 1;
                return task;
            }
            if queue.active == 0 && queue.folders.is_empty() {
                return None;
            }
            self.changed.wait(&mut queue);
        }
    }

    /// Whether the operation was cancelled; the walk then ends.
    fn cancelled(&self) -> bool {
        let cancelled = self.progress.cancel.load(Ordering::Relaxed);
        if cancelled {
            self.queue.lock().cancelled = true;
        }
        cancelled
    }

    fn report(&self, path: PathBuf, error: io::Error) {
        self.queue.lock().failed.push((path, error));
    }

    /// Lists folder `node`, removes its files (or leaves them to share, when there are many) and
    /// adds its subfolders. Returns how many items it held.
    fn empty(&self, node: usize) -> usize {
        if self.cancelled() {
            return 0;
        }
        let path = self.queue.lock().nodes[node].path.clone();
        // Listed in full and closed before going deeper.
        let children = match list_dir(&path) {
            Ok(children) => children,
            Err(e) => {
                let gone = e.kind() == io::ErrorKind::NotFound;
                if !gone {
                    self.report(path, e);
                }
                self.leave(node, !gone);
                return 0;
            }
        };
        let count = children.len();
        let (folders, mut files): (Vec<Child>, Vec<Child>) =
            children.into_iter().partition(|c| c.kind == Kind::Dir);
        let mut failed = false;
        let mut shares = Vec::new();
        if files.len() < PARALLEL_MIN {
            failed = self.remove(&files);
        } else {
            while !files.is_empty() {
                let rest = files.split_off(files.len().min(CHUNK));
                shares.push((node, std::mem::replace(&mut files, rest)));
            }
            // Taken from the end: the first ones first.
            shares.reverse();
        }
        let mut queue = self.queue.lock();
        // One for this listing, so nobody finishes the folder before `done` below.
        queue.nodes[node].left = folders.len() + shares.len() + 1;
        for child in folders.into_iter().rev() {
            let at = queue.nodes.len();
            queue.nodes.push(Node {
                path: child.path,
                readonly: child.readonly,
                parent: Some(node),
                left: 0,
                failed: false,
            });
            queue.folders.push(at);
        }
        queue.files.append(&mut shares);
        drop(queue);
        self.changed.notify_all();
        self.done(node, failed);
        count
    }

    /// Removes files and links; cancel is checked before each. True when one couldn't be.
    fn remove(&self, files: &[Child]) -> bool {
        let mut failed = false;
        for child in files {
            if self.cancelled() {
                break;
            }
            if let Some(e) = account(remove_child(child, self.patience), self.progress) {
                self.report(child.path.clone(), e);
                failed = true;
            }
        }
        failed
    }

    /// One of what was left in folder `node` is dealt with (`failed`: not all of it could be
    /// removed); the last of it removes the folder, then its parent if that was its last, and so
    /// on.
    fn done(&self, mut node: usize, mut failed: bool) {
        loop {
            let mut queue = self.queue.lock();
            if queue.cancelled {
                return;
            }
            let at = &mut queue.nodes[node];
            at.left -= 1;
            at.failed |= failed;
            if at.left > 0 {
                return;
            }
            failed = at.failed;
            let (path, readonly, parent) = (std::mem::take(&mut at.path), at.readonly, at.parent);
            drop(queue);
            let remove = || remove_writable(&path, readonly, |p| fs::remove_dir(p));
            // A folder that stays for a child already reported isn't tried again, which would only
            // spend the waiting budget, and isn't reported itself.
            let result = if failed {
                remove()
            } else {
                self.patience.run(remove)
            };
            if (!failed || result.is_ok())
                && let Some(e) = account(result, self.progress)
            {
                self.report(path, e);
                failed = true;
            }
            let Some(up) = parent else { return };
            node = up;
        }
    }

    /// Folder `node` couldn't be listed (`failed`) or is gone: it is left as it is.
    fn leave(&self, node: usize, failed: bool) {
        let parent = self.queue.lock().nodes[node].parent;
        if let Some(parent) = parent {
            self.done(parent, failed);
        }
    }
}
