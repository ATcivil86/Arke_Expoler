//! Files on the clipboard that aren't there yet (#678).
//!
//! A virtual machine's tools put the files copied on the host on the guest's clipboard as paths in
//! the temp folder, and only bring the files themselves over once they are pasted. File Explorer
//! gets them; Arke read the paths and copied at once, and found nothing. So when the files a
//! paste lists are in the temp folder and missing, or locked by whoever writes them, it waits:
//! until they are there and the writer is done. Files that can be read, or are missing elsewhere,
//! aren't waited for.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long nothing may arrive before they count as really missing.
#[cfg(not(test))]
const PATIENCE: Duration = Duration::from_secs(15);
#[cfg(test)]
const PATIENCE: Duration = Duration::from_secs(2);
/// How long nothing may change before they count as complete.
#[cfg(not(test))]
const SETTLED: Duration = Duration::from_millis(1500);
#[cfg(test)]
const SETTLED: Duration = Duration::from_millis(100);

/// For a paste of `paths`: when they aren't there yet, asks the program that put them on the
/// clipboard for them, as File Explorer asks, and waits for them. What it returns is dropped once
/// they are copied: until then the program is told that they are in use. Background thread.
pub(super) fn fetch(paths: &[PathBuf], cancel: &AtomicBool) -> Option<impl Sized + use<>> {
    are_late(paths).then(|| {
        // Dropped after what was asked through it.
        let ole = crate::platform::sys::clipboard_thread();
        let asked = crate::platform::sys::ask_for_clipboard_files();
        wait(paths, cancel);
        (asked, ole)
    })
}

/// Whether a paste of `paths` has to wait ([`wait`]).
fn are_late(paths: &[PathBuf]) -> bool {
    super::dnd::in_temp_folder(paths) && paths.iter().any(|p| is_missing(p) || is_locked(p))
}

fn is_missing(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Waits until `paths` are there and complete; `false` when they don't come or `cancel` is set.
fn wait(paths: &[PathBuf], cancel: &AtomicBool) -> bool {
    let started = Instant::now();
    let (mut seen, mut since) = (measure(paths), Instant::now());
    while !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(SETTLED / 10);
        let now = measure(paths);
        if now != seen {
            (seen, since) = (now, Instant::now());
        } else if since.elapsed() >= SETTLED
            && !paths.iter().any(|p| is_missing(p) || is_written(p))
        {
            log::info!(
                "paste: files arrived {} ms after it ({} items, {} bytes)",
                started.elapsed().as_millis(),
                seen.0,
                seen.1
            );
            return true;
        } else if since.elapsed() >= PATIENCE {
            log::info!("paste: files on the clipboard are missing or in use, and stay so");
            return false;
        }
    }
    false
}

/// Items and bytes there so far.
fn measure(paths: &[PathBuf]) -> (u64, u64) {
    let mut total = (0, 0);
    let mut stack = paths.to_vec();
    while let Some(path) = stack.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        total.0 += 1;
        if meta.is_dir() {
            let inside = std::fs::read_dir(&path).into_iter().flatten().flatten();
            stack.extend(inside.map(|entry| entry.path()));
        } else {
            total.1 += meta.len();
        }
    }
    total
}

/// Whether a program has the file open so that it can't be read, let alone copied.
fn is_locked(path: &Path) -> bool {
    const FILE_SHARE_ALL: u32 = 7;
    is_refused(path, FILE_SHARE_ALL)
}

/// Whether a program has the file open for writing.
fn is_written(path: &Path) -> bool {
    const FILE_SHARE_READ: u32 = 1;
    is_refused(path, FILE_SHARE_READ)
}

/// Whether how another program has the file open keeps it from being read while `share` is
/// allowed.
#[cfg(windows)]
fn is_refused(path: &Path, share: u32) -> bool {
    use std::os::windows::fs::OpenOptionsExt as _;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(path)
        .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

/// Not told here; the size no longer changing has to do.
#[cfg(not(windows))]
fn is_refused(_: &Path, _: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("arke-late-test-")
            .tempdir()
            .unwrap()
    }

    /// The file comes after the paste and is written bit by bit: it is waited for until the writer
    /// is done.
    #[test]
    fn a_file_that_comes_later_is_waited_for() {
        let dir = temp();
        let path = dir.path().join("late.bin");
        let paths = [path.clone()];
        assert!(are_late(&paths));
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let mut file = std::fs::File::create(path).unwrap();
            for _ in 0..10 {
                file.write_all(&[7; 1000]).unwrap();
                std::thread::sleep(Duration::from_millis(40));
            }
        });
        assert!(wait(&paths, &AtomicBool::new(false)));
        assert_eq!(std::fs::metadata(&paths[0]).unwrap().len(), 10_000);
        writer.join().unwrap();
        assert!(!are_late(&paths), "there now");
    }

    #[test]
    fn files_that_never_come_are_given_up_on() {
        let dir = temp();
        let paths = [dir.path().join("gone.txt")];
        assert!(!wait(&paths, &AtomicBool::new(false)));
        assert!(!wait(&paths, &AtomicBool::new(true)), "cancelled");
        let elsewhere = [PathBuf::from(r"C:\arke-test-no-such-folder\gone.txt")];
        assert!(!are_late(&elsewhere), "deleted files aren't waited for");
    }
}
