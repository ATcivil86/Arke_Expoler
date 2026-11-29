//! "Continue as administrator" (#586): an operation refused for lack of permission (in Program
//! Files, at the root of the system drive) runs again with the system's permission prompt.
//!
//! - [`elevation_of`] picks out what can go through as administrator: items refused with "access
//!   denied", and nothing that was in use, missing or too long, which permission doesn't fix.
//! - Run as administrator, the copy engine shows no window of its own, and would settle a name
//!   conflict by replacing what is there. So a copy or move first has the names in its
//!   destination read on a background thread, and [`settle`] gives every item whose name is
//!   taken the user's answer (Keep both, Skip or Replace) before anything runs. The engine is
//!   only told where each item lands; the platform layer stops it if a name is taken after that.
//! - The operation itself runs like any other job (`ops.rs`, `Explorer::run_elevated`), in the
//!   operation center, with nothing to undo.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::failure::FailReason;
use gpui::Context;
use rust_i18n::t;

use super::{AppEvent, Explorer, spawn_thread};
use crate::shell::{ElevatedOp, FileOp, Landing, ShellError};

/// The answer for the items whose names are taken in the destination, given once for all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConflictChoice {
    /// Each lands under a free name ("a (2).txt").
    KeepBoth,
    /// They stay where they are.
    Skip,
    /// Each replaces the item of its name; a folder merges into it.
    Replace,
}

impl ConflictChoice {
    /// The answers in the order the dialog numbers them: the confirm button, then the others.
    pub(crate) const ANSWERS: [Self; 3] = [Self::KeepBoth, Self::Skip, Self::Replace];
}

/// What can run again as administrator after `op` failed with `error`: the items refused with
/// "access denied" (a folder when something inside it was), or the whole operation when it was
/// refused before it started. `None` when nothing was refused for lack of permission: an item in
/// use, gone or with a path too long fails the same way as administrator. Whether the places are
/// ones elevation can help with is `Shell::can_elevate`'s to say.
pub(crate) fn elevation_of(op: &FileOp, error: &ShellError) -> Option<FileOp> {
    use arke_core::failure::{from_hresult, from_io};
    let denied: Vec<&Path> = match error {
        ShellError::Items { failed } => failed
            .iter()
            .filter(|f| f.reason == FailReason::AccessDenied)
            .map(|f| f.path.as_path())
            .collect(),
        ShellError::Os(e) | ShellError::Path { source: e, .. } => {
            return (from_hresult(e.code()) == FailReason::AccessDenied).then(|| op.clone());
        }
        ShellError::Io(e) => return (from_io(e) == FailReason::AccessDenied).then(|| op.clone()),
        _ => return None,
    };
    if denied.is_empty() {
        return None;
    }
    // A failure reported by name alone (the engine gave no path) still finds its item.
    let hit = |path: &Path| {
        denied.iter().any(|d| {
            arke_core::path::is_same_or_inside(d, path)
                || (d.parent().is_none_or(|p| p.as_os_str().is_empty())
                    && path
                        .file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case(d.as_os_str())))
        })
    };
    let again = match op {
        FileOp::Copy { sources, dest } | FileOp::Move { sources, dest } => {
            // Reported by the item, or by where it was going.
            let sources: Vec<PathBuf> = sources
                .iter()
                .filter(|s| hit(s) || s.file_name().is_some_and(|n| hit(&dest.join(n))))
                .cloned()
                .collect();
            if sources.is_empty() {
                return None;
            }
            let dest = dest.clone();
            if matches!(op, FileOp::Copy { .. }) {
                FileOp::Copy { sources, dest }
            } else {
                FileOp::Move { sources, dest }
            }
        }
        FileOp::Delete { paths, recycle } => {
            let paths: Vec<PathBuf> = paths.iter().filter(|p| hit(p)).cloned().collect();
            if paths.is_empty() {
                return None;
            }
            FileOp::Delete {
                paths,
                recycle: *recycle,
            }
        }
        FileOp::RenameMany { items } => {
            let items: Vec<(PathBuf, String)> = items
                .iter()
                .filter(|(path, name)| hit(path) || hit(&path.with_file_name(name)))
                .cloned()
                .collect();
            if items.is_empty() {
                return None;
            }
            FileOp::RenameMany { items }
        }
        // One item: what failed is it.
        FileOp::Rename { .. } | FileOp::NewFolder { .. } | FileOp::NewFile { .. } => op.clone(),
    };
    Some(again)
}

/// Where each item of `op` lands, run as administrator. `taken` holds the names (lowercased)
/// already in a copy's or move's destination and `dirs` whether each source is a folder;
/// `choice` is the user's answer for the items whose names are taken, `None` before asking.
///
/// `Err` with those items (their indexes in the sources) while there is no answer: no item whose
/// name is taken goes through without a decision. A copy into the item's own folder always keeps
/// both, as it does elsewhere, and a move into its own folder has nothing to do. `Ok(None)` when
/// nothing is left to do (everything skipped).
pub(crate) fn settle(
    op: &FileOp,
    taken: &HashSet<String>,
    dirs: &[bool],
    choice: Option<ConflictChoice>,
) -> Result<Option<ElevatedOp>, Vec<usize>> {
    let (FileOp::Copy { sources, dest } | FileOp::Move { sources, dest }) = op else {
        return Ok(Some(ElevatedOp::plain(op.clone())));
    };
    let is_copy = matches!(op, FileOp::Copy { .. });
    let dest_key = arke_core::path::compare_key(dest);
    // Names in the destination, and those given to earlier items of this operation.
    let mut used = taken.clone();
    let mut kept = Vec::new();
    let mut landings = Vec::new();
    let mut unanswered = Vec::new();
    for (ix, source) in sources.iter().enumerate() {
        let Some(name) = source.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let home = source
            .parent()
            .is_some_and(|p| arke_core::path::compare_key(p) == dest_key);
        if home && !is_copy {
            continue;
        }
        let lower = name.to_lowercase();
        let answer = if home {
            ConflictChoice::KeepBoth
        } else if used.contains(&lower) {
            let Some(choice) = choice else {
                unanswered.push(ix);
                continue;
            };
            choice
        } else {
            used.insert(lower);
            kept.push(source.clone());
            landings.push(Landing::Free);
            continue;
        };
        match answer {
            ConflictChoice::Skip => {}
            ConflictChoice::KeepBoth => {
                let is_dir = dirs.get(ix).copied().unwrap_or(false);
                let free = crate::remote_shell::free_name(&name, is_dir, &used);
                used.insert(free.to_lowercase());
                kept.push(source.clone());
                landings.push(Landing::Renamed(free));
            }
            ConflictChoice::Replace => {
                kept.push(source.clone());
                landings.push(Landing::Replaces);
            }
        }
    }
    if !unanswered.is_empty() {
        return Err(unanswered);
    }
    if kept.is_empty() {
        return Ok(None);
    }
    let dest = dest.clone();
    let op = if is_copy {
        FileOp::Copy {
            sources: kept,
            dest,
        }
    } else {
        FileOp::Move {
            sources: kept,
            dest,
        }
    };
    Ok(Some(ElevatedOp { op, landings }))
}

/// An operation to run as administrator, with what [`settle`] needs to know about its
/// destination, read on a background thread; and, while the user is asked, the items whose names
/// are taken.
pub(crate) struct Pending {
    op: FileOp,
    /// The names in a copy's or move's destination, lowercased.
    taken: HashSet<String>,
    /// Whether each source is a folder.
    dirs: Vec<bool>,
    /// The sources whose names are taken (indexes), once [`settle`] has found them.
    conflicts: Vec<usize>,
}

impl Pending {
    /// Reads what is in `op`'s destination and which sources are folders. Background thread.
    fn read(fs: &dyn arke_core::fs::Fs, op: FileOp) -> Self {
        let (taken, dirs) = match &op {
            FileOp::Copy { sources, dest } | FileOp::Move { sources, dest } => {
                // Unreadable: every name counts as free here, and the engine renames whatever
                // turns out to be taken (nothing replaces anything without an answer).
                let taken: HashSet<String> = fs.read_dir(dest).map_or_default(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|e| e.name.to_lowercase())
                        .collect()
                });
                let dirs: Vec<bool> = sources
                    .iter()
                    .map(|s| fs.stat(s).is_ok_and(|e| e.is_dir_like()))
                    .collect();
                (taken, dirs)
            }
            _ => (HashSet::new(), Vec::new()),
        };
        Self {
            op,
            taken,
            dirs,
            conflicts: Vec::new(),
        }
    }

    /// The dialog's title and text: which names are taken where, and what Replace does to a
    /// folder when one of them is a folder.
    pub(super) fn question(&self) -> (String, String) {
        let (FileOp::Copy { sources, dest } | FileOp::Move { sources, dest }) = &self.op else {
            return (String::new(), String::new());
        };
        let name_of = |path: &Path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        let dest_name = name_of(dest);
        let mut body = match self.conflicts.as_slice() {
            [one] => t!(
                "elevate.conflict_one",
                name = sources
                    .get(*one)
                    .map(PathBuf::as_path)
                    .map(name_of)
                    .unwrap_or_default(),
                dest = dest_name
            ),
            many => t!(
                "elevate.conflict_many",
                count = arke_core::format::format_count(many.len()),
                dest = dest_name
            ),
        }
        .into_owned();
        if self
            .conflicts
            .iter()
            .any(|ix| self.dirs.get(*ix).copied().unwrap_or(false))
        {
            body.push_str(&t!("confirm.gap"));
            body.push_str(&t!("elevate.conflict_folders"));
        }
        (t!("elevate.conflict_title").into_owned(), body)
    }
}

impl Explorer {
    /// "Continue as administrator", on the error toast or in the operation center: runs `op`
    /// again as administrator. For a copy or move, what is in the destination is read in the
    /// background first, so any name conflict is settled with the user before anything runs.
    pub(crate) fn continue_elevated(&mut self, op: FileOp, cx: &mut Context<Self>) {
        self.error = None;
        self.error_action = None;
        if !matches!(op, FileOp::Copy { .. } | FileOp::Move { .. }) {
            self.run_elevated(ElevatedOp::plain(op), cx);
            return;
        }
        let fs = Arc::clone(&self.services.fs);
        let tx = self.events_tx.clone();
        spawn_thread("elevate-names", move || {
            let pending = Pending::read(&*fs, op);
            let _ = tx.send(AppEvent::ElevateChecked(Box::new(pending)));
        });
        cx.notify();
    }

    /// What is in the destination is known: runs the operation, or asks about the names that are
    /// taken first (the dialog opens on the next frame, see `poll_elevate_ask`).
    pub(super) fn handle_elevate_checked(
        &mut self,
        mut pending: Box<Pending>,
        cx: &mut Context<Self>,
    ) {
        match settle(&pending.op, &pending.taken, &pending.dirs, None) {
            Ok(Some(op)) => self.run_elevated(op, cx),
            Ok(None) => {}
            Err(conflicts) => {
                pending.conflicts = conflicts;
                self.elevate_ask = Some(pending);
                cx.notify();
            }
        }
    }

    /// The user answered about the names that are taken: runs what is left as administrator.
    pub(super) fn elevate_decided(
        &mut self,
        pending: &Pending,
        choice: ConflictChoice,
        cx: &mut Context<Self>,
    ) {
        match settle(&pending.op, &pending.taken, &pending.dirs, Some(choice)) {
            Ok(Some(op)) => self.run_elevated(op, cx),
            // Everything skipped.
            Ok(None) => {}
            Err(left) => log::warn!("{} name conflicts left without an answer", left.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::ItemFailure;

    fn failure(path: &str, reason: FailReason) -> ItemFailure {
        ItemFailure::new(PathBuf::from(path), reason, String::new())
    }

    fn copy(sources: &[&str], dest: &str) -> FileOp {
        FileOp::Copy {
            sources: sources.iter().map(PathBuf::from).collect(),
            dest: PathBuf::from(dest),
        }
    }

    /// Only items refused for lack of permission run again as administrator: a copy keeps the
    /// sources that were refused (by themselves, inside them, or where they were going), a delete
    /// the selected items holding a refused path. Items in use, gone or with a path too long
    /// aren't offered: permission doesn't fix them.
    #[test]
    fn only_access_denied_is_offered_to_run_as_administrator() {
        let op = copy(
            &[r"C:\s\a.txt", r"C:\s\b", r"C:\s\c.txt"],
            r"C:\Program Files\X",
        );
        let error = ShellError::Items {
            failed: vec![
                failure(r"C:\s\a.txt", FailReason::AccessDenied),
                failure(r"C:\Program Files\X\b\inner.dll", FailReason::AccessDenied),
                failure(r"C:\s\c.txt", FailReason::InUse),
            ],
        };
        assert_eq!(
            elevation_of(&op, &error),
            Some(copy(&[r"C:\s\a.txt", r"C:\s\b"], r"C:\Program Files\X"))
        );
        let delete = FileOp::Delete {
            paths: vec![PathBuf::from(r"C:\.cache"), PathBuf::from(r"C:\other")],
            recycle: true,
        };
        let denied = ShellError::Items {
            failed: vec![failure(r"C:\.cache\x\y.bin", FailReason::AccessDenied)],
        };
        assert_eq!(
            elevation_of(&delete, &denied),
            Some(FileOp::Delete {
                paths: vec![PathBuf::from(r"C:\.cache")],
                recycle: true,
            })
        );
        for reason in [
            FailReason::InUse,
            FailReason::Gone,
            FailReason::PathTooLong,
            FailReason::ReadOnly,
            FailReason::BadName,
            FailReason::DiskFull,
            FailReason::Other,
        ] {
            let error = ShellError::Items {
                failed: vec![failure(r"C:\.cache", reason)],
            };
            assert_eq!(elevation_of(&delete, &error), None, "{reason:?}");
        }
        // Refused as a whole, before any item: the whole operation.
        let new_folder = FileOp::NewFolder {
            parent: PathBuf::from(r"C:\"),
            name: "New folder".into(),
        };
        let refused = ShellError::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(
            elevation_of(&new_folder, &refused),
            Some(new_folder.clone())
        );
        let missing = ShellError::Io(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert_eq!(elevation_of(&new_folder, &missing), None);
        assert_eq!(elevation_of(&new_folder, &ShellError::Unsupported), None);
        // Reported by name alone.
        let by_name = ShellError::Items {
            failed: vec![failure("C.TXT", FailReason::AccessDenied)],
        };
        assert_eq!(
            elevation_of(&op, &by_name),
            Some(copy(&[r"C:\s\c.txt"], r"C:\Program Files\X"))
        );
    }

    fn taken(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| n.to_lowercase()).collect()
    }

    /// No item whose name is taken goes to the engine without the user's answer: until there is
    /// one, settling only says which items are in conflict. With it, every one of them lands as
    /// answered, a name given to an earlier item counts as taken too, and Keep both picks names
    /// nothing has.
    #[test]
    fn a_conflicting_item_never_passes_without_a_decision() {
        let op = copy(
            &[r"C:\s\a.txt", r"C:\s\b.txt", r"C:\s\Docs", r"C:\t\a.txt"],
            r"C:\pf",
        );
        let dirs = [false, false, true, false];
        let names = taken(&["A.TXT", "docs", "a (2).txt"]);
        assert_eq!(settle(&op, &names, &dirs, None), Err(vec![0, 2, 3]));
        // A name given to an earlier item of the same operation is taken too.
        assert_eq!(
            settle(&op, &taken(&["other.txt"]), &dirs, None),
            Err(vec![3])
        );
        // Nothing taken: everything lands under its own name.
        let distinct = copy(&[r"C:\s\a.txt", r"C:\s\Docs"], r"C:\pf");
        let free = settle(&distinct, &taken(&["other.txt"]), &[false, true], None)
            .unwrap()
            .unwrap();
        assert_eq!(free.landings, [Landing::Free, Landing::Free]);
        assert!(free.renames_on_collision());

        let both = settle(&op, &names, &dirs, Some(ConflictChoice::KeepBoth))
            .unwrap()
            .unwrap();
        assert_eq!(both.op, op);
        assert_eq!(
            both.landings,
            [
                Landing::Renamed("a (3).txt".into()),
                Landing::Free,
                Landing::Renamed("Docs (2)".into()),
                Landing::Renamed("a (4).txt".into()),
            ]
        );
        assert!(both.renames_on_collision(), "nothing is replaced");

        let skip = settle(&op, &names, &dirs, Some(ConflictChoice::Skip))
            .unwrap()
            .unwrap();
        assert_eq!(skip.op, copy(&[r"C:\s\b.txt"], r"C:\pf"));
        assert_eq!(skip.landings, [Landing::Free]);

        let replace = settle(&op, &names, &dirs, Some(ConflictChoice::Replace))
            .unwrap()
            .unwrap();
        assert_eq!(
            replace.landings,
            [
                Landing::Replaces,
                Landing::Free,
                Landing::Replaces,
                Landing::Replaces
            ]
        );
        assert!(!replace.renames_on_collision());
        assert_eq!(
            replace.replaced(),
            [
                PathBuf::from(r"C:\pf\a.txt"),
                PathBuf::from(r"C:\pf\Docs"),
                PathBuf::from(r"C:\pf\a.txt"),
            ]
        );

        // Everything skipped: nothing to run.
        let lone = copy(&[r"C:\s\a.txt"], r"C:\pf");
        assert_eq!(
            settle(&lone, &names, &[false], Some(ConflictChoice::Skip)),
            Ok(None)
        );
    }

    /// A copy into the item's own folder keeps both without asking, as anywhere else; a move into
    /// its own folder has nothing to do. Other operations have no names to settle.
    #[test]
    fn own_folder_copies_keep_both_and_other_operations_pass_as_they_are() {
        let names = taken(&["a.txt"]);
        let own = copy(&[r"C:\pf\a.txt"], r"C:\PF");
        let settled = settle(&own, &names, &[false], None).unwrap().unwrap();
        assert_eq!(settled.landings, [Landing::Renamed("a (2).txt".into())]);
        let moved = FileOp::Move {
            sources: vec![PathBuf::from(r"C:\pf\a.txt")],
            dest: PathBuf::from(r"C:\pf"),
        };
        assert_eq!(settle(&moved, &names, &[false], None), Ok(None));
        let delete = FileOp::Delete {
            paths: vec![PathBuf::from(r"C:\pf\a.txt")],
            recycle: false,
        };
        assert_eq!(
            settle(&delete, &names, &[], None),
            Ok(Some(ElevatedOp::plain(delete.clone())))
        );
    }
}
