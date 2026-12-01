//! Tabs on top (the horizontal layout): the tab strip sits in the title row, as in Edge, Chrome or
//! File Explorer on Windows 11, so the tabs don't take a row of their own. The row is the title
//! row of the panes, or of the page shown instead of them: after the sidebar's header (back,
//! forward, refresh, which lines up with it) the tabs take what is left; then what is shown puts
//! its tools (the folder's search box resting as its magnifier, a page's search box and
//! buttons); then the window buttons.
//!
//! The search box rests as a magnifier rather than moving to the pane's path row: it stays the
//! window's one box (each pane keeps its query, switching panes swaps it, `explorer/top_bar.rs`),
//! and the pane's row keeps all its width for the path bar and its buttons. Typed in, it opens
//! and the tabs give way, shrinking and then scrolling as they do in a narrow window.
//!
//! Empty title bar drags the window, and a double click there maximizes it (the system handles
//! both through the caption hit test): the space before the tabs, after them (`strip-drag`),
//! between the tools, and the bands above and below the controls. Drag areas are only siblings of
//! the controls, never around or behind them: the system asks GPUI about the window control area
//! under the pointer, and a tab or button over one wouldn't hide it.

use gpui::{AnyElement, Context, Window, div, prelude::*, px};

use super::{Tab, Workspace};
use crate::theme;

/// The drag areas between the tools, one id each (a page has at most three tools).
const TOOL_GAPS: [&str; 4] = [
    "title-tool-gap-0",
    "title-tool-gap-1",
    "title-tool-gap-2",
    "title-tool-gap-3",
];

impl Workspace {
    /// Tabs on top: the title row with the tab strip, then `tools` (what is shown puts there:
    /// its search box, its buttons), then the window buttons. See the module docs.
    pub(super) fn tab_title_row(
        &self,
        tools: Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The window buttons and the space after them, which the bands above and below the
        // controls leave alone (maximized, the buttons reach up to the screen edge).
        let caption_w = theme::h_ctl() * 3. + theme::s_2() * 2. + theme::s_8();
        // The bands stop short of the tallest tab (a split one is taller than the controls), so
        // no part of a tab is under one.
        let tallest = if self.tabs.iter().any(Tab::is_split) {
            theme::h_row() + theme::s_8()
        } else {
            theme::h_ctl().max(theme::h_row())
        };
        let band = ((theme::h_bar() - tallest) / 2.).max(px(0.));
        let mut row = div()
            .id("title-row")
            .debug_selector(|| "title-row".to_owned())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(theme::h_bar())
            // The search box's width is worked out from the row's (`explorer/top_bar.rs`).
            .child(self.title_layout.measure_row())
            .child(
                super::drag_area("title-band-top", cx)
                    .absolute()
                    .top_0()
                    .left_0()
                    .right(caption_w)
                    .h(band),
            )
            .child(
                super::drag_area("title-band-bottom", cx)
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right(caption_w)
                    .h(band),
            )
            .child(
                super::drag_area("title-tabs-lead", cx)
                    .debug_selector(|| "title-tabs-lead".to_owned())
                    .flex_none()
                    .h_full()
                    .w(theme::s_8()),
            )
            .child(self.render_tab_strip(window, cx));
        for (ix, tool) in tools.into_iter().enumerate() {
            let gap = if ix == 0 { theme::s_8() } else { theme::s_2() };
            row = row
                .child(
                    super::drag_area(TOOL_GAPS[ix.min(TOOL_GAPS.len() - 1)], cx)
                        .flex_none()
                        .h_full()
                        .w(gap),
                )
                .child(tool);
        }
        row.child(
            super::drag_area("caption-lead", cx)
                .debug_selector(|| "caption-lead".to_owned())
                .flex_none()
                .h_full()
                .w(theme::s_8()),
        )
        .child(crate::explorer::caption_group(window))
        .child(
            super::drag_area("title-end", cx)
                .flex_none()
                .h_full()
                .w(theme::s_8()),
        )
        .into_any_element()
    }
}
