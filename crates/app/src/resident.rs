//! Running in the background with no window (tray only, or autostart at sign-in): Arke gives back
//! what it doesn't need until a window opens again.
//!
//! - Frees its own caches: decoded thumbnails and icons, and the in-memory compressed thumbnails.
//!   The disk cache stays, so the next window gets its thumbnails back without decoding again.
//! - Lowers the process's memory priority, so Windows trims its pages first under pressure, and
//!   turns on EcoQoS (power throttling), so what still runs (index updates) uses efficiency
//!   cores at low clocks.
//! - A few seconds later, once the closed window's views and images are gone, compacts the heap
//!   (off the UI thread), so the freed memory goes back to Windows where it can.
//! - The platform gives back the GPU memory the closed windows used (third_party/README.md, "GPU
//!   memory after the last window"), and the thumbnail and icon loaders end their idle threads
//!   (`arke_core::loader`).
//!
//! It doesn't force the working set out (`EmptyWorkingSet`): that only pages it out, and the next
//! window would page it back in. The GPU device stays too: making it again costs 0.2–0.6 s, and
//! with no window the vsync thread already sleeps (third_party/README.md).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::App;

use crate::workspace::Workspace;

static RESIDENT: AtomicBool = AtomicBool::new(false);
/// Counts each time background mode is entered, so only the latest stay compacts the heap.
static STAY: AtomicU64 = AtomicU64::new(0);

/// How long after the last window closes the heap is compacted: the window's views, images and
/// text layouts are dropped after its close is handled, some over the next frames.
const COMPACT_AFTER: Duration = Duration::from_secs(3);

/// Heap compactions done (tests).
#[cfg(test)]
pub(crate) static HEAP_COMPACTIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Enters background mode when the last window closes, and leaves it when one opens.
pub(crate) fn watch(cx: &mut App) {
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            enter(cx);
        }
    })
    .detach();
    cx.observe_new(|_: &mut Workspace, _, _| leave()).detach();
}

/// No window is open: free caches and lower the process's priority.
pub(crate) fn enter(cx: &mut App) {
    if RESIDENT.swap(true, Ordering::AcqRel) {
        return;
    }
    crate::media::MediaStore::release_all(cx);
    crate::platform::sys::set_background_priority(true);
    compact_heap_later(cx);
    log::info!("no window open: freed caches, lowered memory priority, EcoQoS on");
}

/// A window opens: back to normal priority. Caches refill as the window asks for them.
pub(crate) fn leave() {
    if RESIDENT.swap(false, Ordering::AcqRel) {
        crate::platform::sys::set_background_priority(false);
        log::info!("window open: normal priority");
    }
}

/// Compacts the heap [`COMPACT_AFTER`] from now on a background thread, if Arke is still in the
/// same stay in background mode by then (a window opened meanwhile cancels it).
fn compact_heap_later(cx: &App) {
    let stay = STAY.fetch_add(1, Ordering::AcqRel) + 1;
    let executor = cx.background_executor().clone();
    let clock = executor.clone();
    executor
        .spawn(async move {
            clock.timer(COMPACT_AFTER).await;
            if !RESIDENT.load(Ordering::Acquire) || STAY.load(Ordering::Acquire) != stay {
                return;
            }
            let started = Instant::now();
            let largest_free = crate::platform::sys::compact_heap();
            #[cfg(test)]
            HEAP_COMPACTIONS.fetch_add(1, Ordering::Relaxed);
            log::info!(
                "no window open: heap compacted in {:.1} ms, largest free block {} KB",
                started.elapsed().as_secs_f64() * 1000.0,
                largest_free / 1024
            );
        })
        .detach();
}

/// Whether Arke is in background mode (tests).
#[cfg(test)]
pub(crate) fn is_resident() -> bool {
    RESIDENT.load(Ordering::Acquire)
}
