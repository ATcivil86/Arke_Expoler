//! The status chip (#528): the folder's item count and, with a selection, how many are selected
//! and their size, in a small label at the bottom-left corner of the list, like Obsidian's status
//! bar. It used to be in the pane row, where it took room from the path bar.
//!
//! - Each pane draws its own, over its own list (in the column view, over the current folder's
//!   column). It floats over the rows rather than taking a row of its own; scrolled to the end, the
//!   blank space after the last row (`view::list_tail`, and a little for search results) keeps
//!   every row clear of it, and the sideways scrollbar starts after it.
//! - Quiet: small muted text on the paper's own color, a hairline on the sides facing the list,
//!   square where it meets the list's edges and rounded at its outer corner. No buttons: to
//!   deselect, click empty space.
//! - The size is what the selection's totals already know (`selection_totals.rs`): files, and
//!   folders once their size has been computed; nothing is computed for it.
//! - Settings › Files and folders can hide it. Screen readers still find the counts then, in a
//!   status line of no size.

use std::cell::Cell;

use arke_core::format::{format_count, format_size};
use gpui::{AnyElement, App, Pixels, div, prelude::*, px};
use rust_i18n::t;

use super::Explorer;
use super::path_bar::SlotWidth;
use crate::a11y::A11yExt as _;
use crate::theme;

/// The chip's height.
fn chip_h() -> Pixels {
    theme::s_24()
}

/// What the chip measured of itself on the last frame.
#[derive(Default)]
pub(crate) struct StatusChip {
    /// How wide it was drawn: the sideways scrollbar under it starts after it.
    width: SlotWidth,
    /// Whether it is drawn this frame (set before the list is built).
    shown: Cell<bool>,
}

impl Explorer {
    /// What the chip says: the folder's or the search's info ("6 items"), and with a selection
    /// "1 selected · 12 B". `None` where no list is shown for it to count (a folder that failed to
    /// open, an empty disc).
    fn status_texts(&self, cx: &App) -> Option<(String, Option<String>)> {
        let blank_disc =
            self.blank_disc.is_some() && self.view().is_none_or(|entries| entries.is_empty());
        if self.failed.is_some() || blank_disc {
            return None;
        }
        let info = self.info_parts(cx).join(" · ");
        let selection = self.chip_selection_text();
        (!info.is_empty() || selection.is_some()).then_some((info, selection))
    }

    /// "3 selected · 1.2 MB": the size as far as the selection's totals know it (folders count
    /// once their size is known). In search results only the count, once something is selected
    /// (until then the hit under the cursor only stands in for a selection).
    fn chip_selection_text(&self) -> Option<String> {
        let count = if self.search.mode {
            if !self.search_pick.picked {
                return None;
            }
            self.search_selected_count()
        } else {
            self.selection.len()
        };
        if count == 0 {
            return None;
        }
        let mut text = t!("sel.count", count = format_count(count)).into_owned();
        if let Some(size) = self.selected_size().filter(|_| !self.search.mode) {
            text.push_str(" · ");
            text.push_str(&format_size(size));
        }
        Some(text)
    }

    /// The chip, over the bottom-left corner of the list (drawn in its `relative()` box). That
    /// corner is the paper's, rounded like it, or in the column view the current folder's column,
    /// `column` from the list's left edge, square. With the chip turned off, only a status line
    /// for screen readers.
    pub(super) fn render_status_chip(
        &self,
        column: Option<Pixels>,
        cx: &App,
    ) -> Option<AnyElement> {
        self.status_chip.shown.set(false);
        let (info, selection) = self.status_texts(cx)?;
        let spoken = crate::a11y::active().then(|| match &selection {
            Some(selection) if !info.is_empty() => format!("{info}, {selection}"),
            Some(selection) => selection.clone(),
            None => info.clone(),
        });
        if !self.display.status_chip {
            let spoken = spoken?;
            return Some(
                div()
                    .id("status-chip-a11y")
                    .a11y(gpui::Role::Status, spoken)
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .size_0()
                    .into_any_element(),
            );
        }
        self.status_chip.shown.set(true);
        let mut chip = div()
            .id("status-chip")
            .debug_selector(|| "status-chip".to_owned())
            .a11y_lazy(gpui::Role::Status, move || spoken.unwrap_or_default())
            .absolute()
            .left(column.unwrap_or_default())
            .bottom_0()
            .max_w(gpui::relative(0.7))
            .h(chip_h())
            .flex()
            .items_center()
            .gap(theme::s_12())
            .px(theme::s_8())
            .border_t_1()
            .border_r_1()
            .border_color(theme::line())
            .bg(theme::surface())
            .text_size(theme::fs_12())
            .text_color(theme::text_muted())
            // The wheel still scrolls the list under it; a press doesn't reach a row hidden
            // behind it.
            .block_mouse_except_scroll()
            .child(super::view::slot_probe(&self.status_chip.width))
            .when(!info.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "status-chip-info".to_owned())
                        .min_w_0()
                        .truncate()
                        .child(info),
                )
            })
            .children(selection.map(|selection| {
                div()
                    .debug_selector(|| "status-chip-selection".to_owned())
                    .flex_none()
                    .child(selection)
            }));
        // Square where it meets the list's edges, rounded at its outer corner. Set on the style:
        // the corner-by-corner helpers take no theme token.
        let bottom_left = if column.is_some() {
            px(0.)
        } else {
            theme::r_paper()
        };
        let radii = &mut chip.style().corner_radii;
        radii.top_right = Some(theme::r_8().into());
        radii.bottom_left = Some(bottom_left.into());
        Some(chip.into_any_element())
    }

    /// Where the sideways scrollbar along the list's bottom starts: after the chip, while it is
    /// drawn.
    pub(super) fn status_chip_inset(&self) -> Pixels {
        if self.status_chip.shown.get() {
            self.status_chip.width.get()
        } else {
            px(0.)
        }
    }

    /// Blank items of height `item` to add after a list's last row so that, scrolled to the end,
    /// no row is left under the chip (lists without `view.rs`'s own blank tail: search results).
    pub(super) fn status_chip_tail(&self, item: Pixels) -> usize {
        if !self.status_chip.shown.get() || item <= px(0.) {
            return 0;
        }
        // One or two rows, so the cast can't truncate.
        (chip_h() / item).ceil() as usize
    }

    /// Tests: the chip's text as drawn, or `None` where none is drawn.
    #[cfg(test)]
    pub(crate) fn status_chip_text_for_test(&self, cx: &App) -> Option<String> {
        if !self.display.status_chip {
            return None;
        }
        let (info, selection) = self.status_texts(cx)?;
        Some(match selection {
            Some(selection) if !info.is_empty() => format!("{info} · {selection}"),
            Some(selection) => selection,
            None => info,
        })
    }
}
