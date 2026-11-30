//! The status chip (#528): the item count and, with a selection, its count and size in a small
//! label at the list's bottom-left corner, not in the pane row; one per pane, hidden by its
//! setting, and never over the last row once the list is scrolled to its end.

use arke_core::format::format_size;
use gpui::{Bounds, Pixels, point, px, size};

use super::*;

const DIR: &str = r"C:\chip";
const OTHER: &str = r"C:\other";
const LONG: &str = r"C:\long";

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} drawn"))
}

/// A window `width` wide on [`DIR`]: two files of 12 and 30 bytes and a folder.
fn open(
    cx: &mut TestAppContext,
    width: f32,
) -> (Entity<Workspace>, Entity<Explorer>, &mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(DIR, vec![file("a.txt", 12), file("b.txt", 30), dir("sub")]);
    fs.insert_dir(format!(r"{DIR}\sub"), vec![]);
    fs.insert_many(OTHER, 2);
    fs.insert_many(LONG, 60);
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::new(FakeShell::default()), DIR);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(DIR));
    cx.simulate_resize(size(px(width), px(650.)));
    settle(cx);
    (ws, view, cx)
}

fn chip_text(cx: &mut VisualTestContext, view: &Entity<Explorer>) -> Option<String> {
    view.update(cx, |v, cx| v.status_chip_text_for_test(cx))
}

fn set_chip(cx: &mut VisualTestContext, on: bool) {
    cx.update(|_, cx| {
        crate::settings::SettingsStore::global(cx)
            .update(cx, |s, cx| s.update(|st| st.status_chip = on, cx));
    });
    settle(cx);
}

/// "3 items", in a chip at the paper's bottom-left corner, small, under the pane row.
#[gpui::test]
fn the_chip_shows_the_item_count_at_the_lists_corner(cx: &mut TestAppContext) {
    let (_ws, view, cx) = open(cx, 1200.);
    assert_eq!(chip_text(cx, &view).as_deref(), Some("3 items"));
    let chip = bounds(cx, "status-chip");
    let paper = bounds(cx, "paper");
    assert!(
        (chip.left() - paper.left()).abs() <= px(1.)
            && (chip.bottom() - paper.bottom()).abs() <= px(1.),
        "at the corner: {chip:?} in {paper:?}"
    );
    assert!(
        chip.size.width < paper.size.width / 3. && chip.size.height <= theme_chip_h() + px(1.),
        "a small chip, not a row: {chip:?}"
    );
    assert!(chip.top() >= bounds(cx, "pane-row").bottom());
    assert!(cx.debug_bounds("status-chip-selection").is_none());
}

/// The chip's height (`explorer/status_chip.rs`).
fn theme_chip_h() -> Pixels {
    crate::theme::s_24()
}

/// With a file selected: "3 items · 1 selected · 12 B"; with nothing selected again, the count
/// alone.
#[gpui::test]
fn a_selection_adds_its_count_and_size(cx: &mut TestAppContext) {
    let (_ws, view, cx) = open(cx, 1200.);
    view.update(cx, |v, cx| {
        v.selection.clear();
        v.selection.select_name(Arc::from("a.txt"));
        cx.notify();
    });
    settle(cx);
    let selected = t!("sel.count", count = "1");
    assert_eq!(
        chip_text(cx, &view),
        Some(format!("3 items · {selected} · {}", format_size(12)))
    );
    assert!(cx.debug_bounds("status-chip-selection").is_some());
    // Both files: their sizes add up.
    view.update(cx, |v, cx| {
        v.selection
            .select_names([Arc::from("a.txt"), Arc::from("b.txt")]);
        cx.notify();
    });
    settle(cx);
    let selected = t!("sel.count", count = "2");
    assert_eq!(
        chip_text(cx, &view),
        Some(format!("3 items · {selected} · {}", format_size(42)))
    );
    view.update(cx, |v, cx| {
        v.selection.clear();
        cx.notify();
    });
    settle(cx);
    assert_eq!(chip_text(cx, &view).as_deref(), Some("3 items"));
}

/// Settings › Files and folders hides the chip; turned on again it comes back.
#[gpui::test]
fn the_setting_hides_the_chip(cx: &mut TestAppContext) {
    let (_ws, view, cx) = open(cx, 1200.);
    assert!(cx.debug_bounds("status-chip").is_some());
    set_chip(cx, false);
    assert!(cx.debug_bounds("status-chip").is_none());
    assert_eq!(chip_text(cx, &view), None);
    set_chip(cx, true);
    assert!(cx.debug_bounds("status-chip").is_some());
    assert_eq!(chip_text(cx, &view).as_deref(), Some("3 items"));
}

/// The status lines a screen reader is given, by their labels.
fn spoken_status(cx: &mut VisualTestContext) -> Vec<String> {
    settle(cx);
    let json = cx
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("the tree is built once a screen reader is connected");
    let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .filter(|n| n["aria"]["role"].as_str() == Some("Status"))
        .filter_map(|n| n["aria"]["label"].as_str().map(str::to_owned))
        .collect()
}

/// Screen readers find the counts in a status line: the chip's, and with the chip turned off one
/// of no size in its place.
#[gpui::test]
fn screen_readers_find_the_counts(cx: &mut TestAppContext) {
    let (_ws, view, cx) = open(cx, 1200.);
    view.update(cx, |v, cx| {
        v.selection.clear();
        v.selection.select_name(Arc::from("a.txt"));
        cx.notify();
    });
    cx.simulate_a11y_activation();
    let selected = t!("sel.count", count = "1");
    let heard = |lines: &[String]| {
        lines
            .iter()
            .any(|l| l.contains("3 items") && l.contains(&*selected))
    };
    let shown = spoken_status(cx);
    assert!(heard(&shown), "{shown:?}");
    set_chip(cx, false);
    assert!(cx.debug_bounds("status-chip").is_none());
    let hidden = spoken_status(cx);
    assert!(heard(&hidden), "{hidden:?}");
}

/// Split view: each pane counts its own folder, in a chip over its own list.
#[gpui::test]
fn each_split_pane_has_its_own_chip(cx: &mut TestAppContext) {
    let (ws, left, cx) = open(cx, 1600.);
    left.update(cx, |_, cx| cx.emit(ExplorerEvent::ToggleSplit));
    cx.run_until_parked();
    let right = ws.update(cx, |ws, _| ws.pane_views()[1].clone());
    right.update(cx, |e, cx| {
        e.navigate(PathBuf::from(OTHER), NavKind::New, cx);
    });
    wait_until(cx, &right, "right pane", loaded(OTHER));
    settle(cx);
    assert_eq!(chip_text(cx, &left).as_deref(), Some("3 items"));
    assert_eq!(chip_text(cx, &right).as_deref(), Some("2 items"));
    // A selection on one side shows in its chip only.
    right.update(cx, |v, cx| {
        if let Some(entries) = v.view() {
            v.selection.select_all(&entries);
        }
        cx.notify();
    });
    settle(cx);
    let selected = t!("sel.count", count = "2");
    assert!(
        chip_text(cx, &right).is_some_and(|t| t.contains(&*selected)),
        "{:?}",
        chip_text(cx, &right)
    );
    assert_eq!(chip_text(cx, &left).as_deref(), Some("3 items"));
    // The chip found is one of the two, inside its own pane's paper.
    let chip = bounds(cx, "status-chip");
    let half = px(1600.) / 2.;
    assert!(
        chip.size.width < half / 2.,
        "a chip per pane, not one across both: {chip:?}"
    );
}

/// A long folder scrolled to its end: the last row is above the chip, nothing of it behind it.
#[gpui::test]
fn the_last_row_is_clear_of_the_chip_at_the_end(cx: &mut TestAppContext) {
    let (_ws, view, cx) = open(cx, 1200.);
    view.update(cx, |e, cx| {
        e.navigate(PathBuf::from(LONG), NavKind::New, cx);
    });
    wait_until(cx, &view, LONG, loaded(LONG));
    settle(cx);
    let last: &'static str = Box::leak(format!("row-{}", 59).into_boxed_str());
    assert!(cx.debug_bounds(last).is_none(), "60 rows don't fit");
    let paper = bounds(cx, "paper").center();
    for _ in 0..10 {
        cx.simulate_event(gpui::ScrollEvent {
            position: point(paper.x, paper.y),
            delta: gpui::ScrollDelta::Lines(point(0., -100.)),
            ..gpui::ScrollEvent::default()
        });
        settle(cx);
    }
    let row = bounds(cx, last);
    let chip = bounds(cx, "status-chip");
    assert!(
        row.bottom() <= chip.top(),
        "the last row {row:?} clears the chip {chip:?}"
    );
}
