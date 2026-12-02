//! Rendering for `Explorer`.
//!
//! - **Top bar** is drawn on the frame (transparent): back/forward/up, path, filter box, drag area,
//!   window buttons.
//! - **Paper** (`surface` + `elev_2`): context bar, column headers, list; toasts sit in the paper's
//!   bottom-right.
//!
//! Only `theme` tokens are allowed (enforced by `tests::ui_code_uses_theme_tokens`).

use rust_i18n::t;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use arke_core::SortColumn;
use arke_core::format::format_count;
use arke_core::search::MAX_HITS;
use gpui::{
    AnyElement, App, ClickEvent, Context, MouseButton, MouseDownEvent, MouseUpEvent,
    NavigationDirection, ObjectFit, Pixels, SharedString, Window, div, img, prelude::*, px, svg,
};

use super::drop_policy::Role;
use super::fold::{self, Info, RowLayout, RowParts, SelectionLayout, SelectionParts};
use super::layout;
use super::ops::DeletePermanently;
use super::toolbar::ToolbarStop as _;
use super::{
    CopyFiles, CutFiles, DeleteFiles, Explorer, ExplorerEvent, FocusOtherPane, GoBack, GoForward,
    NewFolder, OpenSelected, PasteFiles, RenameFile, ViewColumns, ViewDetails, ViewMode,
};
use super::{DropPlace, TakesDrops as _};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::theme::{self, UiFont as _};
use crate::workspace::TooltipBelowExt as _;

pub(super) mod buttons;
pub(super) mod cells;
mod list;
pub(super) mod toasts;

use buttons::vertical_divider;
use cells::lists_shares;

/// Above this many selected items their totals aren't computed (total size, the preview's
/// summary): only the count is shown
pub(super) const SIZE_SUM_MAX: usize = 5_000;
/// Below this pane width context bar buttons show icons only
fn compact_bar() -> gpui::Pixels {
    crate::theme::scaled_px(860.)
}
/// Below this pane width "Copy to/Move to the other side" show icons only (split view)
fn peer_labels_min() -> gpui::Pixels {
    crate::theme::scaled_px(600.)
}

impl Explorer {
    // ───────────────────────── Top bar (on the frame) ─────────────────────────

    /// The search box at `width` (see [`super::top_bar`]). At the width of a button it shows only
    /// its magnifier until clicked (or Ctrl+F). Its conditions are tokens before the text, counted
    /// in one when the box is too narrow for them (`search_tokens.rs`).
    pub(super) fn render_filter_box(
        &mut self,
        state: layout::SearchBox,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = state == layout::SearchBox::Typing;
        let active = !self.query.is_empty() || self.search.mode;
        let collapsed = width <= theme::h_ctl();
        // Not in use but holding text: it shows from its start and ends in "…"; the tooltip has
        // all of it.
        let summary = !focused && !collapsed && !self.query.is_empty();
        // The text after the tokens.
        let typed = SharedString::from(self.filter_input.read(cx).text().to_owned());
        let counted = !self.filter_terms.is_empty()
            && !self.tokens_fit(width, self.search_chrome_width(window), window, cx);
        let tokens = if collapsed {
            None
        } else {
            self.render_tokens(counted, cx)
        };
        let filter_box = div()
            .id("filter-box")
            .debug_selector(|| "filter-box".to_owned())
            .key_context("FilterBar")
            .on_action(cx.listener(Self::filter_to_list))
            // Backspace at the start of the text takes the last token.
            .capture_action(
                cx.listener(|this, _: &crate::text_input::Backspace, _, cx| {
                    if this.backspace_into_tokens(cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .w_full()
            .map(|d| Self::search_box_presses(d, collapsed, summary, cx))
            .overflow_hidden()
            .when(collapsed, |d| {
                d.tooltip_below(if self.query.is_empty() {
                    t!("filter.placeholder").into_owned()
                } else {
                    self.query.clone()
                })
            })
            .when(summary, |d| d.tooltip_below(self.query.clone()))
            .h(theme::h_ctl())
            .flex()
            .items_center()
            .gap(theme::s_6())
            .when(collapsed, gpui::Styled::justify_center)
            .when(!collapsed, |d| d.pl(theme::s_12()).pr(theme::s_4()))
            .rounded(theme::r_8())
            .border_1()
            .map(|d| {
                let (fill, line) = crate::components::search_field(focused, active);
                d.bg(fill).border_color(line)
            })
            .child(
                svg()
                    .path(Icon::Search.path())
                    .size(theme::icon())
                    .flex_none()
                    .text_color(if active {
                        theme::text_muted()
                    } else {
                        theme::text_subtle()
                    }),
            )
            .children(tokens)
            // Clip overflowing text so it doesn't draw under the scope chip.
            .when(!collapsed, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .when(summary, |d| {
                            d.relative()
                                .truncate()
                                .text_color(theme::text())
                                .child(self.search_summary_measure())
                                .child(typed)
                        })
                        .when(!summary, |d| d.child(self.filter_input.clone())),
                )
            })
            .when(!self.query.is_empty() && !collapsed, |d| {
                d.child(Self::filter_clear(cx))
            })
            // Scope other than "this folder": show it on the right.
            .when(!collapsed, |d| d.children(self.render_scope_chip(focused, cx)));
        let filter_box = Self::bind_scope_actions(filter_box, cx);
        div()
            .relative()
            .flex_none()
            .w(width)
            .min_w(theme::h_ctl())
            .child(filter_box)
            // While the box has focus, the scope strip shows below (this folder / subfolders / this
            // PC). It collapses once typing starts so it doesn't cover the list (Tab or the scope
            // chip reopens it).
            // Not while the box's edit menu is open (right-click on the empty box): the menu is
            // what was asked for.
            .when(
                focused
                    && !self.panel.dismissed
                    && (self.query.is_empty() || self.panel.strip_open)
                    && !self.filter_input.read(cx).menu_open(),
                |d| d.child(self.render_scope_strip(width, window, cx)),
            )
    }

    /// The × in the filter box: clear the text and go back to "this folder".
    fn filter_clear(cx: &mut Context<Self>) -> impl IntoElement {
        crate::components::IconButton::new("filter-clear", Icon::Close, t!("a11y.clear_filter"))
            .size(crate::components::IconButtonSize::Small)
            .into_div()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.reset_filter(cx);
                window.focus(&this.list_focus, cx);
                cx.notify();
            }))
    }

    // ───────────────────────── Context bar ─────────────────────────

    /// Shorter texts in the pane row (in split view or when the pane is narrow).
    pub(super) fn compact_bar(&self) -> bool {
        self.pane.split || self.measured.bar_width < compact_bar()
    }

    /// With nothing selected, the pane row's end before the view buttons: paste and new folder.
    /// The folder's item count is in the status row under the list (#528).
    pub(super) fn render_folder_actions(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .child(self.info_probe())
            .flex()
            .min_w_0()
            // Squeezed past its buttons (a small window at a large scale): cut off, rather than
            // drawn over the view buttons.
            .overflow_hidden()
            .items_center()
            .gap(theme::s_4())
            .child(self.render_folder_buttons(compact, cx))
            .into_any_element()
    }

    /// The folder's info that never folds: the comparison's chip, paste and new folder, measured
    /// for the row (#474).
    fn render_folder_buttons(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        // A server's share list takes no new items.
        let loaded = self.model.is_some() && !lists_shares(self.current_path());
        let can_paste = loaded && !self.search.mode && self.services.shell.clipboard_has_files();
        div()
            .relative()
            .child(slot_probe(&self.row_slots.rest))
            .flex()
            .min_w_0()
            .items_center()
            .gap(theme::s_4())
            .children(self.render_compare_chip(cx))
            .when(can_paste, |d| {
                d.child(action_button(
                    "paste",
                    Icon::Paste,
                    t!("ctx.paste"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.paste_files(&PasteFiles, w, cx)),
                ))
            })
            // Regular button, not accent: new folder isn't common enough to be the loudest thing on
            // screen.
            .when(loaded && !self.search.mode, |d| {
                d.child(action_button(
                    "new-folder",
                    Icon::FolderPlus,
                    t!("ctx.new_folder"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.new_folder(&NewFolder, w, cx)),
                ))
            })
    }

    /// View tools: sort, details/icons/columns with the view options flyout, preview pane, split.
    /// The first ones fold as `fold` says (#474): the switcher gives way to the view options
    /// button alone, Sort moves into "⋯" (the selection's, or one here with nothing selected).
    pub(super) fn render_view_controls(
        &self,
        fold: &RowLayout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Split panes are half width: the switcher is always folded into the view options button
        // there (the flyout has the same choices), leaving room for Copy to/Move to.
        let switcher = fold.switcher() && !self.pane.split;
        let tools = div()
            .relative()
            .child(self.tools_probe())
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_4())
            .when(fold.tools_more(), |d| d.child(more_button("row-more", cx)))
            // Search results keep their own order (relevance, or their headers).
            .when(!self.search.mode && !fold.sort_folded(), |d| {
                d.child(self.render_sort_options(window, cx))
            })
            .when(switcher, |d| d.child(self.render_view_switcher(window, cx)))
            .when(!switcher, |d| {
                d.child(self.render_view_options(false, window, cx))
            })
            .when(self.pane.pair_toggles && !fold.toggles_folded(), |d| {
                d.child(self.render_dual_toggles(cx))
            });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_4())
            .child(tools)
            .child(preview_button(self.display.preview_pane, cx))
            .child(split_button(
                self.pane.split,
                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ExplorerEvent::ToggleSplit)),
            ))
    }

    /// Details, Icons and Columns, with the view options flyout's chevron at the end.
    fn render_view_switcher(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The shared segmented control, as the search scope strip: a recessed track with the
        // current view raised in it.
        crate::components::Segmented::new()
            .into_div()
            .debug_selector(|| "view-switcher".to_owned())
            .flex_none()
            .items_center()
            .child(segment(
                "view-details",
                Icon::ViewList,
                self.view_mode == ViewMode::Details,
                t!("ctx.view_details"),
                cx.listener(|this, _: &ClickEvent, w, cx| {
                    this.view_details(&ViewDetails, w, cx);
                }),
            ))
            .child(segment(
                "view-icons",
                Icon::ViewGrid,
                self.view_mode == ViewMode::Icons,
                self.icons.size.tooltip(),
                cx.listener(|this, _: &ClickEvent, _, cx| this.show_icons(cx)),
            ))
            .child(segment(
                "view-columns",
                Icon::ViewColumns,
                self.view_mode == ViewMode::Columns,
                t!("ctx.view_columns"),
                cx.listener(|this, _: &ClickEvent, w, cx| {
                    this.view_columns(&ViewColumns, w, cx);
                }),
            ))
            .child(self.render_view_options(true, window, cx))
    }

    /// A click on a Delete button: Shift deletes permanently after asking, as in File Explorer.
    fn delete_clicked(&mut self, e: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.modifiers().shift {
            self.delete_permanently(&DeletePermanently, w, cx);
        } else {
            self.delete_files(&DeleteFiles, w, cx);
        }
    }

    /// The selection's buttons in the pane row, drawn as `layout` says (see [`Self::row_layout`]).
    /// How many are selected and their size are in the status row under the list (#528).
    pub(super) fn render_selection_actions(
        &self,
        layout: SelectionLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = self.selection.len();
        // Split view with both sides on different folders: Copy to/Move to take the room of the
        // regular buttons. Same folder: they'd copy items onto themselves, so they're left out and
        // the regular buttons come back.
        let order = hide_order(self.peer_target().is_some(), count);
        if layout.folded() {
            return self.render_folded_selection(cx);
        }
        let shows = |act: Act| {
            order
                .iter()
                .position(|a| *a == act)
                .is_some_and(|ix| layout.shows(ix))
        };
        let peer_actions = self.render_peer_actions(
            layout.labels,
            shows(Act::CopyToPeer),
            shows(Act::MoveToPeer),
            cx,
        );
        let row = div()
            .debug_selector(|| "selection-actions".to_owned())
            .relative()
            .child(self.info_probe())
            .flex()
            .min_w_0()
            .items_center()
            .gap(theme::s_4())
            .overflow_hidden()
            .children(peer_actions);
        Self::add_selection_buttons(row, shows, cx)
            // The buttons that didn't fit, in the selection's menu.
            .when(layout.more(), |d| d.child(more_button("sel-more", cx)))
            .into_any_element()
    }

    /// Adds to the selection's `row` the regular buttons that `shows` keeps there, in drawing
    /// order: Open, Cut, Copy, Rename and Delete.
    fn add_selection_buttons(
        row: gpui::Div,
        shows: impl Fn(Act) -> bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // Action buttons are always icon-only to keep the bar uncluttered.
        let compact = true;
        row
            // Next to Copy to/Move to there are no Open, Cut, Copy and Rename buttons: Enter,
            // Ctrl+X, Ctrl+C, F2 and the context menu still work.
            .when(shows(Act::Open), |d| {
                d.child(action_button(
                    "sel-open",
                    Icon::ArrowRight,
                    t!("sel.open"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| {
                        this.open_selected(&OpenSelected, w, cx);
                    }),
                ))
            })
            .when(shows(Act::Cut), |d| {
                d.child(action_button(
                    "sel-cut",
                    Icon::Cut,
                    t!("sel.cut"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.cut_files(&CutFiles, w, cx)),
                ))
            })
            .when(shows(Act::Copy), |d| {
                d.child(action_button(
                    "sel-copy",
                    Icon::Copy,
                    t!("sel.copy"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| this.copy_files(&CopyFiles, w, cx)),
                ))
            })
            .when(shows(Act::Rename), |d| {
                d.child(action_button(
                    "sel-rename",
                    Icon::Rename,
                    t!("sel.rename"),
                    Tone::Normal,
                    compact,
                    cx.listener(|this, _: &ClickEvent, w, cx| {
                        this.rename_file(&RenameFile, w, cx);
                    }),
                ))
            })
            .when(shows(Act::Delete), |d| {
                d.child(action_button(
                    "sel-delete",
                    Icon::Trash,
                    t!("sel.delete"),
                    Tone::Danger,
                    compact,
                    cx.listener(Self::delete_clicked),
                ))
            })
    }

    /// The widths the selection's layouts are made of (see [`fold`]), from the tokens they are
    /// drawn with: the buttons in `order` and, in split view (`peer`), what Copy to/Move to's
    /// labels add.
    fn selection_parts(
        &self,
        order: &[Act],
        peer: Option<&Path>,
        window: &Window,
    ) -> SelectionParts {
        let divider = px(1.) + theme::s_4() * 2.;
        let icon_button = theme::s_6() * 2. + theme::icon();
        // Outlined: a 1 px border on each side.
        let outlined = theme::s_8() * 2. + theme::icon() + px(2.);
        let buttons = order
            .iter()
            .map(|act| {
                let w = match act {
                    Act::MoveToPeer => outlined,
                    // With the divider that ends Copy to/Move to, 4 px after them.
                    Act::CopyToPeer => outlined + theme::s_4() + divider,
                    _ => icon_button,
                };
                f32::from(w)
            })
            .collect();
        let labels = peer
            .filter(|_| self.measured.paper_width >= peer_labels_min())
            .map_or(px(0.), |peer| {
                let name = peer_name(peer);
                [
                    t!("sel.copy_to", name = name),
                    t!("sel.move_to", name = name),
                ]
                .iter()
                .map(|label| {
                    let text = super::top_bar::text_width(
                        label,
                        theme::fs_12(),
                        gpui::FontWeight::NORMAL,
                        window,
                    )
                    .ceil();
                    // The gap between the icon and the label.
                    theme::s_6() + text
                })
                .fold(px(0.), |sum, w| sum + w)
            });
        SelectionParts {
            buttons,
            labels: f32::from(labels),
            more: f32::from(theme::h_ctl_sm()),
            gap: f32::from(theme::s_4()),
        }
    }

    /// How the pane row fits next to the path bar's share of it (#388, #474, #528): the view
    /// switcher gives way to the view options button, Sort moves into "⋯", the selection's
    /// buttons move into "⋯" one at a time (see [`fold`]). The share comes from the pane's width
    /// alone ([`Self::path_bar_share`]), so the folder shown, deep or not, changes nothing here;
    /// the path bar collapses levels in whatever box it gets. The room is what the path bar, the
    /// row's info (the folder's buttons or the selection's) and the view tools that fold took on
    /// the last frame: their sum doesn't change with what they show, so the choice settles at
    /// once. With nothing selected the info stays as wide as it was drawn. Before the row was
    /// laid out, the pane's width decides between everything and everything folded.
    pub(super) fn row_layout(&self, selecting: bool, window: &Window) -> RowLayout {
        let info = if selecting {
            let count = self.selection.len();
            let peer = self.peer_target();
            let order = hide_order(peer.is_some(), count);
            Info::Selection(self.selection_parts(order, peer, window))
        } else {
            Info::Folder {
                rest: f32::from(self.row_slots.rest.get()),
            }
        };
        // Synchronized browsing and compare (the last pane of a split tab): 28 px each, 4 apart,
        // and the gap before them. A pinned tab has no synchronized browsing.
        let toggles = if self.pane.pair_toggles {
            let n = if self.locked { 1. } else { 2. };
            (theme::s_6() * 2. + theme::icon()) * n + theme::s_4() * n
        } else {
            px(0.)
        };
        // The view options button: padding, the view's icon, a gap and the chevron.
        let view = theme::s_6() * 2. + theme::icon() + theme::s_2() + theme::icon_sm();
        let parts = RowParts {
            // Padding, Details, Icons and Columns, the chevron, 2 px apart.
            switcher: f32::from(if self.pane.split {
                view
            } else {
                theme::s_2() * 2. + theme::scaled_px(28.) * 3. + theme::s_20() + theme::s_2() * 3.
            }),
            view: f32::from(view),
            // As wide as the view options button, and a gap.
            sort: if self.search.mode {
                0.
            } else {
                f32::from(view + theme::s_4())
            },
            toggles: f32::from(toggles),
            more: f32::from(theme::h_ctl_sm() + theme::s_4()),
            info,
        };
        let path = self.path_bar.slot.get();
        if path <= px(0.) {
            let needs = if self.pane.split { 600. } else { 720. };
            let room = if selecting && self.measured.paper_width < theme::scaled_px(needs) {
                0.
            } else {
                f32::INFINITY
            };
            return fold::row_layout(room, 0., &parts);
        }
        let (info, tools) = (self.row_slots.info.get(), self.row_slots.tools.get());
        let [path, info, tools] = [path, info, tools].map(f32::from);
        let room = path + info + tools;
        let share = self.path_bar_share();
        let layout = fold::row_layout(room, share, &parts);
        // Once per change: the row draws on every hover.
        let seen = (path, info, tools, share, layout);
        if log::log_enabled!(target: "arke::fold", log::Level::Debug)
            && self.row_slots.logged.replace(Some(seen)) != Some(seen)
        {
            let (info_width, tools_width) = parts.widths(&layout);
            log::debug!(
                target: "arke::fold",
                "room {room} = path slot {path} + info {info} + tools {tools}; path bar's share \
                 {share}, info {info_width} and tools {tools_width} wide: {layout:?}",
            );
        }
        layout
    }

    /// The width the path bar keeps in this pane's row, whatever folder it shows (#528): see
    /// [`fold::path_bar_width`], from the pane's width with the preview pane it spans.
    pub(super) fn path_bar_share(&self) -> f32 {
        fold::path_bar_width(
            f32::from(self.measured.bar_width),
            f32::from(theme::scaled_px(1.)),
        )
    }

    /// Tests: the width the path bar keeps in this pane's row.
    #[cfg(test)]
    pub(crate) fn path_bar_share_for_test(&self) -> Pixels {
        px(self.path_bar_share())
    }

    /// Tests: "⋯" pressed, wherever it is.
    #[cfg(test)]
    pub(crate) fn open_more_menu_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        self.open_more_menu(gpui::point(size.width / 2., size.height / 3.), window, cx);
    }

    /// Tests: the pane row's slots and what its layout was decided from, to say why a row came
    /// out as it did.
    #[cfg(test)]
    pub(crate) fn row_debug_for_test(&self) -> String {
        format!(
            "path slot {:?}, info {:?}, tools {:?}; {:?}",
            self.path_bar.slot.get(),
            self.row_slots.info.get(),
            self.row_slots.tools.get(),
            self.row_fold,
        )
    }

    /// Records the width of the pane row's info (the folder's or the selection's buttons) for
    /// [`Self::row_layout`], drawing once more when it changed, as the path bar's slot does
    /// (they change together, so this adds no frame of its own).
    fn info_probe(&self) -> impl IntoElement + use<> {
        slot_probe(&self.row_slots.info)
    }

    /// Records the width of the view tools that fold ("⋯", Sort, the view switcher or button) for
    /// [`Self::row_layout`], as [`Self::info_probe`] does.
    fn tools_probe(&self) -> impl IntoElement + use<> {
        slot_probe(&self.row_slots.tools)
    }

    /// The selection's "⋯" or the view tools' was pressed: the menu it opens has what the row
    /// folded into it. The selection's menu gets "Sort by" while Sort is folded (#474); the
    /// folder's background menu has it anyway.
    pub(super) fn open_more_menu(
        &mut self,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_early_menu();
        self.row_fold.menu_from_more = true;
        self.open_context_menu(position, window, cx);
        self.row_fold.menu_from_more = false;
    }

    /// The selection in a narrow pane: "⋯" alone, which opens the selection's context menu under
    /// it: open, cut, copy, rename, delete, copy or move to the other side are all there.
    fn render_folded_selection(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .debug_selector(|| "selection-actions".to_owned())
            .relative()
            .child(self.info_probe())
            .flex()
            .flex_none()
            .items_center()
            .child(more_button("sel-more", cx))
            .into_any_element()
    }

    /// The other pane's folder, when copying or moving there makes sense: split view with the other
    /// side somewhere else. Both sides on the same folder would copy items onto themselves.
    fn peer_target(&self) -> Option<&Path> {
        let peer = self.pane.peer.as_deref()?;
        (self.current_path() != Some(peer)).then_some(peer)
    }

    /// Split view: "Copy to/Move to the other side", naming the destination, as far as they are
    /// drawn (`copy`, `moves`; the rest is in "⋯"). In a narrow pane they show only their icons
    /// (the tooltip still names the destination), since a label cut down to "…" says nothing.
    fn render_peer_actions(
        &self,
        labels: bool,
        copy: bool,
        moves: bool,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let name = peer_name(self.peer_target().filter(|_| copy || moves)?);
        Some(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(theme::s_4())
                .when(copy, |d| {
                    d.child(peer_button(
                        "sel-copy-peer",
                        Icon::Copy,
                        t!("sel.copy_to", name = name),
                        "Alt+C",
                        labels,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.transfer_to_peer(false, cx);
                        }),
                    ))
                })
                .when(moves, |d| {
                    d.child(peer_button(
                        "sel-move-peer",
                        Icon::Cut,
                        t!("sel.move_to", name = name),
                        "Alt+M",
                        labels,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.transfer_to_peer(true, cx);
                        }),
                    ))
                })
                .child(vertical_divider()),
        )
    }

    /// Where a drop on item `ix` goes, and whether the item itself is that target (drawn as
    /// one). A folder takes drops itself. A file inside a folder expanded in the list passes them
    /// to that folder, which is where it sits (#260): dropped on the folder's own file, a file
    /// stays put instead of moving up a level. Other files take none (the list's folder does).
    pub(super) fn drop_dir(&self, ix: usize) -> Option<(PathBuf, bool)> {
        if self.search.mode {
            return None;
        }
        let model = self.model.as_ref()?;
        let entry = self.view()?.get(ix)?.clone();
        if entry.is_dir_like() {
            return Some((model.path.join(&*entry.name), true));
        }
        arke_core::tree::parent(&entry.name).map(|parent| (model.path.join(parent), false))
    }

    /// The program, batch script or shortcut item `ix` is, which opens files dropped on it
    /// (#458), as a place to drop on; `None` for any other item, and in search results.
    pub(super) fn drop_program(&self, ix: usize) -> Option<PathBuf> {
        if self.search.mode {
            return None;
        }
        let model = self.model.as_ref()?;
        let view = self.view()?;
        let entry = view.get(ix)?;
        (!entry.is_dir_like() && super::dnd::runs_dropped_files(&entry.name))
            .then(|| model.path.join(&*entry.name))
    }

    /// Total size of the selection: its files, and its folders whose size is known. Skipped
    /// when too many are selected (see [`Self::selection_totals`]).
    pub(crate) fn selected_size(&self) -> Option<u64> {
        self.selection_totals()?.size
    }

    /// What the status row under the list says about the folder or the search: the item
    /// count and the like (`explorer/status_chip.rs`).
    pub(crate) fn info_parts(&self, cx: &App) -> Vec<String> {
        let mut parts: Vec<String> = Vec::new();
        if self.search.global {
            return self.computer_info(cx);
        }
        if self.search.mode {
            if let Some(r) = &self.search.results {
                let mut s = tn!("info.matched", r.matched as usize).into_owned();
                if r.matched as usize > MAX_HITS {
                    s.push_str(&t!("info.showing_first", count = format_count(MAX_HITS)));
                }
                parts.push(s);
                let scanned = if r.contents {
                    tn!("info.content_read", r.read as usize).into_owned()
                } else {
                    t!("info.scanned", count = format_count(r.scanned as usize)).into_owned()
                };
                parts.push(if r.searching {
                    t!("info.searching", scanned = scanned).into_owned()
                } else {
                    scanned
                });
                if r.truncated {
                    parts.push(t!("info.truncated").into_owned());
                }
                if r.errors > 0 {
                    parts.push(tn!("info.unreadable", r.errors as usize).into_owned());
                }
            }
            return parts;
        }
        // Once the list says "Loading", the old folder's counts would read as the new one's.
        if let Some(model) = self.model.as_ref().filter(|_| !self.show_loading) {
            let total = format_count(model.entries.len());
            parts.push(if self.is_filtering() {
                let shown = self.view().map_or(0, |v| v.len());
                t!("info.filtered", shown = format_count(shown), total = total).into_owned()
            } else {
                tn!("info.items", model.entries.len()).into_owned()
            });
            if self.is_filtering() {
                parts.extend(self.content_info());
            }
            if self.hidden_count > 0 {
                let count = format_count(self.hidden_count);
                parts.push(if self.compact_bar() {
                    t!("info.hidden_short", count = count).into_owned()
                } else {
                    t!("info.hidden", count = count).into_owned()
                });
            }
            // Cached contents of a network folder: fresh data still loading or server unreachable.
            if self.showing_cached {
                parts.push(if self.error.is_some() {
                    t!("info.cached_offline").into_owned()
                } else {
                    t!("info.cached_refreshing").into_owned()
                });
            }
        }
        if self.pending.is_some() {
            parts.push(t!("info.loading").into_owned());
        }
        parts
    }
}

// ───────────────────────── Shared components ─────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Normal,
    Danger,
}

/// Outlines the pane the search box is searching, while it's typed in. Drawn over the paper; it
/// takes no clicks.
/// Split view: the active pane's thin accent edge, drawn over the paper's border (a shadow would
/// show through the translucent paper and tint the whole pane).
fn active_outline() -> impl IntoElement {
    div()
        .debug_selector(|| "active-pane-outline".to_owned())
        .absolute()
        .inset_0()
        .rounded(theme::r_paper())
        .border_1()
        .border_color(theme::signal_line())
}

fn search_outline() -> impl IntoElement {
    div()
        .debug_selector(|| "search-target".to_owned())
        .absolute()
        .inset_0()
        .rounded(theme::r_paper())
        .border_2()
        .border_color(theme::signal_line())
}

/// The other pane's folder as Copy to/Move to name it.
fn peer_name(peer: &Path) -> String {
    peer.file_name().map_or_else(
        || peer.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The selection's buttons, as [`hide_order`] lists them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Open,
    Rename,
    Cut,
    Copy,
    MoveToPeer,
    CopyToPeer,
    Delete,
}

/// The selection's buttons in the order they move into "⋯" as the pane row narrows (#528), the
/// least used first: Open (Enter and a double click do it), Rename (F2), Cut, Copy, and Delete
/// last. In split view Copy to/Move to the other side take the place of Open, Cut, Copy and
/// Rename; Move to goes before Copy to, as Cut goes before Copy.
const fn hide_order(peer: bool, count: usize) -> &'static [Act] {
    match (peer, count) {
        (true, _) => &[Act::MoveToPeer, Act::CopyToPeer, Act::Delete],
        (false, 1) => &[Act::Open, Act::Rename, Act::Cut, Act::Copy, Act::Delete],
        (false, _) => &[Act::Open, Act::Cut, Act::Copy, Act::Delete],
    }
}

/// "⋯", for what the pane row has no room for (`id`: the selection's, or the view tools' with
/// nothing selected): it opens the selection's context menu under it, or the folder's, which
/// have them all (see [`Explorer::open_more_menu`]).
fn more_button(id: &'static str, cx: &mut Context<Explorer>) -> impl IntoElement + use<> {
    crate::components::IconButton::new(id, Icon::More, t!("sel.more"))
        .size(crate::components::IconButtonSize::Medium)
        .quiet()
        .into_div()
        .tooltip_below(t!("sel.more").to_string())
        // A screen reader's Enter and the keyboard in the pane row: opens where Shift+F10 would
        // (#322).
        .a11y_on_click(open_selection_menu(cx.entity().downgrade()))
        .toolbar_menu(id, open_selection_menu(cx.entity().downgrade()))
        // Opens on press, like the other menus.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_more_menu(event.position, window, cx);
            }),
        )
}

/// Opens "⋯"'s menu where Shift+F10 would: "⋯" pressed by a screen reader or from the keyboard.
fn open_selection_menu(
    this: gpui::WeakEntity<Explorer>,
) -> impl Fn(&mut Window, &mut App) + 'static {
    move |window, cx| {
        let size = window.viewport_size();
        let at = gpui::point(size.width / 2., size.height / 3.);
        let _ = this.update(cx, |this, cx| {
            this.open_more_menu(at, window, cx);
        });
    }
}

/// What the last render worked out about the pane's size: the window, the paper, the pane row
/// and the list, whether the preview pane fits, and the Details columns. Set before each render
/// (`before_render`, the list and the grid as they are drawn); read by layout, drawing and
/// hit testing until the next.
pub(crate) struct Measured {
    /// Window size and scale factor (PDF pages render in device pixels).
    pub(super) screen: (gpui::Size<Pixels>, f32),
    /// The paper's box: [`Self::bar_width`] without a split tab's shared preview, which the
    /// rightmost pane's top bar spans but its paper doesn't.
    pub(super) paper_width: Pixels,
    /// Full pane width including the preview pane. The top bar and context bar span it, so it
    /// decides which buttons collapse.
    bar_width: Pixels,
    /// Whether and how wide the preview pane fits at this width.
    pub(super) fit: layout::Fit,
    /// The list's width; decides whether columns and the filter box collapse.
    pub(super) pane_width: Pixels,
    /// Details (or search results) column geometry; `None` in the grid and the column view.
    pub(super) cols: Option<layout::Columns>,
    /// Sideways scroll the header was drawn at in this render (`None`: no header), to redraw it
    /// if the list clamps its own.
    pub(super) header_x: Rc<Cell<Option<Pixels>>>,
    /// Display scale, for thumbnail decode sizes.
    pub(super) ui_scale: f32,
    /// The grid's column count, from its width.
    pub(crate) grid_cols: usize,
}

impl Measured {
    pub(super) fn new() -> Self {
        Self {
            screen: (
                gpui::size(theme::scaled_px(1280.), theme::scaled_px(800.)),
                1.,
            ),
            paper_width: theme::scaled_px(1000.),
            bar_width: theme::scaled_px(1000.),
            fit: layout::Fit::default(),
            pane_width: theme::scaled_px(1000.),
            cols: None,
            header_x: Rc::default(),
            ui_scale: 1.,
            grid_cols: 1,
        }
    }
}

/// Path slot, info and tools widths, the path bar's share, and the layout last logged for the
/// pane row.
type FoldLogged = (f32, f32, f32, f32, RowLayout);

/// What the pane row measured of itself on the last frame, for [`Explorer::row_layout`]: the
/// widths of its info, of its view tools and of what never folds, and the layout last logged.
/// Only this module reads or changes it.
pub(super) struct RowSlots {
    /// Width of the folder's or the selection's buttons. With the path bar's slot it is the room
    /// the path bar and the selection share (#388).
    info: super::path_bar::SlotWidth,
    /// Width of the view tools that fold ("⋯", Sort, the view switcher or button): part of the
    /// room the row shares out (#474).
    tools: super::path_bar::SlotWidth,
    /// Width of the folder's buttons, which never fold (paste, new folder, the comparison's
    /// chip, #474).
    rest: super::path_bar::SlotWidth,
    /// What the row's layout was last logged with (`arke::fold` at debug level, #528).
    logged: Cell<Option<FoldLogged>>,
}

impl RowSlots {
    pub(super) fn new() -> Self {
        Self {
            info: super::path_bar::SlotWidth::default(),
            tools: super::path_bar::SlotWidth::default(),
            rest: super::path_bar::SlotWidth::default(),
            logged: Cell::new(None),
        }
    }
}

/// Records the width of the element it's drawn in into `slot`, drawing once more on the next
/// frame when it changed: a refresh while drawing is dropped (#528).
fn slot_probe(slot: &super::path_bar::SlotWidth) -> impl IntoElement + use<> {
    let slot = Rc::clone(slot);
    gpui::canvas(
        move |b, window, _| {
            if slot.replace(b.size.width) != b.size.width {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Context bar action: icon plus label.
fn action_button(
    id: &'static str,
    icon: Icon,
    label: impl std::fmt::Display,
    tone: Tone,
    compact: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    use crate::components::{Button, ButtonVariant, IconButton, IconButtonSize};
    // Destructive actions look like the others until pointed at (`ButtonVariant::QuietDanger`).
    let danger = tone == Tone::Danger;
    let label = SharedString::from(label.to_string());
    // At half width keep only the icon and move the label to the tooltip.
    let button = if compact {
        IconButton::new(id, icon, label.clone())
            .size(IconButtonSize::Medium)
            .quiet()
            .danger(danger)
            .into_div()
            .tooltip_below(label)
    } else {
        Button::new(id, label)
            .icon(icon)
            .variant(if danger {
                ButtonVariant::QuietDanger
            } else {
                ButtonVariant::Quiet
            })
            .into_div()
    };
    button.toolbar_button(id, on_click)
}

/// List background and the preview pane: drops into the current folder (from the other pane or
/// from Explorer), as the drop policy says; not highlighted, the drag card names the folder.
fn accept_drops_into(
    d: gpui::Stateful<gpui::Div>,
    here: PathBuf,
    cx: &mut Context<Explorer>,
) -> gpui::Stateful<gpui::Div> {
    d.drop_target(
        DropPlace::folder(here, Role::ListBackground, Explorer::drop_tab(cx)).not_for_favorites(),
    )
}

/// Toggle the side preview pane (setting shared by all tabs).
fn preview_button(on: bool, cx: &mut Context<Explorer>) -> impl IntoElement + use<> {
    use crate::settings::SettingsStore;
    crate::components::Toggle::new("toggle-preview", Icon::Preview, t!("ctx.preview"), on)
        .into_div()
        .toolbar_button(
            "toggle-preview",
            cx.listener(move |_, _: &ClickEvent, _, cx| {
                SettingsStore::global(cx)
                    .update(cx, |s, cx| s.update(|st| st.preview_pane = !on, cx));
            }),
        )
        .tooltip_below(t!("ctx.preview"))
}

/// Split / unsplit.
fn split_button(
    split: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = if split {
        t!("ctx.split_off")
    } else {
        t!("ctx.split_on")
    };
    crate::components::Toggle::new(
        // Different ids per state so the old tooltip ("Split into two panes") doesn't linger
        // after the click.
        if split { "toggle-split-off" } else { "toggle-split" },
        Icon::Split,
        label.clone(),
        split,
    )
    .into_div()
    // One id in both states, so the keyboard stays on it.
    .toolbar_button("toggle-split", on_click)
    .tooltip_below(label)
}

/// Split view "Copy to/Move to the other side": thin accent outline naming the destination.
fn peer_button(
    id: &'static str,
    icon: Icon,
    label: impl std::fmt::Display,
    key: &'static str,
    show_label: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(theme::h_ctl_sm())
        .px(theme::s_8())
        .flex()
        // Truncate the folder name when space is short so the button isn't squeezed out.
        .when(show_label, |d| d.flex_shrink(1.).min_w(theme::s_32()))
        .when(!show_label, gpui::Styled::flex_none)
        .items_center()
        .gap(theme::s_6())
        .rounded(theme::r_8())
        .border_1()
        .border_color(theme::signal_line())
        .cursor_pointer()
        .text_size(theme::fs_12())
        .text_color(theme::text())
        .hover(|s| s.bg(theme::signal_wash()))
        .child(
            svg()
                .path(icon.path())
                .size(theme::icon())
                .flex_none()
                .text_color(theme::signal()),
        )
        .when(show_label, |d| {
            d.child(div().min_w_0().truncate().child(label.to_string()))
        })
        .a11y_lazy(gpui::Role::Button, || label.to_string())
        .aria_keyshortcuts(key)
        .tooltip_below(format!("{label} ({key})"))
        .toolbar_button(id, on_click)
}

/// One segment of a segmented toggle.
fn segment(
    id: &'static str,
    icon: Icon,
    active: bool,
    tip: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(crate::theme::scaled_px(28.))
        .h(super::viewopts::segment_h())
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .map(|d| crate::components::segment(d, active, theme::text_subtle()))
        .toolbar_button(id, on_click)
        .child(
            svg()
                .path(icon.path())
                .size(theme::icon())
                .text_color(if active {
                    theme::text()
                } else {
                    theme::text_subtle()
                }),
        )
        .a11y_lazy(gpui::Role::RadioButton, || tip.to_string())
        .aria_toggled(crate::a11y::toggled(active))
        .tooltip_below(tip.to_string())
}

impl Explorer {
    /// Floating layers over the list: path bar menus, context menu, Quick Look.
    fn render_floating(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        [
            self.render_path_overlays(window, cx),
            self.render_context_menu(cx),
            self.preview
                .update(cx, |p, cx| p.render_quick_look(window, cx)),
            self.render_confirm(window, cx),
            self.render_conflicts(window, cx),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

impl Explorer {
    /// Split view: a press in this side makes it the active one. Dividers stop their presses,
    /// so they call this themselves.
    pub(super) fn activate_on_press(&self, cx: &mut Context<Self>) {
        if self.pane.split && !self.pane.active {
            cx.emit(ExplorerEvent::Activated);
        }
    }

    /// Before each render: measure widths, collect background results, start background work as
    /// needed (preview, parent, folder sizes).
    fn before_render(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_frame(window, cx);
        self.follow_localized(cx);
        // Windows' type names arrive after the first sort: order by what the column shows.
        if self.sort.uses(SortColumn::Type)
            && self.resort.type_names != Some(arke_core::format::type_names_version())
        {
            self.ensure_sorted(cx);
        }
        self.track_notice_exit(cx);
        self.track_progress_toasts(cx);
        self.measured.screen = (window.viewport_size(), window.scale_factor());
        let window_w = window.viewport_size().width;
        // A split tab's shared preview takes its room first; the panes share the rest.
        self.measured.paper_width =
            (window_w - theme::sidebar_width() - self.pane.reserve) * self.pane.share;
        self.measured.bar_width = self.measured.paper_width
            + if self.pane.trailing {
                self.pane.reserve
            } else {
                px(0.)
            };
        self.measured.fit = self.compute_fit(self.measured.paper_width, window_w);
        self.measured.pane_width = self.measured.paper_width
            - if self.display.preview_pane && self.measured.fit.preview {
                self.measured.fit.preview_w
            } else {
                px(0.)
            };
        // While a column divider is dragged, Name keeps its width: fitting it to the other
        // columns live would move the dragged column's left edge, which the drag measures from.
        // It fits again on release.
        let held_name = self
            .details
            .holds_name()
            .then(|| self.measured.cols.map(|c| c.name))
            .flatten();
        self.measured.cols = self.compute_columns(held_name);
        self.measured.header_x.set(None);
        self.poll_pending_create(cx);
        self.poll_pending_rename(window, cx);
        self.poll_too_big_ask(window, cx);
        self.poll_properties_ask(window, cx);
        self.poll_conflict_ask(window, cx);
        self.schedule_notice_dismiss(cx);
        self.sync_preview(cx);
        self.sync_video(window, cx);
        self.sync_parent_column();
        self.sync_link_targets();
        self.sync_folder_sizes(cx);
        self.sync_cloud_states(window, cx);
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::redraw::drawing(cx.entity_id());
        crate::a11y::sync(window);
        #[cfg(test)]
        {
            self.renders += 1;
        }
        // What the lists below ask of the media cache this frame replaces what they asked before.
        let (window_id, view) = (window.window_handle().window_id(), cx.entity_id());
        self.media
            .update(cx, |m, cx| m.drawing(window_id, view, cx));
        self.before_render(window, cx);
        let searching = self.search_box_state(window, cx) == layout::SearchBox::Typing;
        div()
            .id("explorer")
            .key_context("Explorer")
            .size_full()
            .flex()
            .flex_col()
            .text_color(theme::text())
            .ui_font()
            .text_size(theme::fs_14())
            .map(|d| Self::root_actions(d, cx))
            // Split view: clicking a side makes it active.
            .on_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.activate_on_press(cx);
            }))
            .map(|d| Self::mouse_navigation(d, cx))
            .child(
                // The paper: the single sheet holding the list
                div()
                    .debug_selector(|| "paper".to_owned())
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .mr(self.paper_margin_right())
                    .mb(theme::paper_gap())
                    .rounded(theme::r_paper())
                    .bg(theme::paper())
                    .shadow(theme::elev_2())
                    .children(backdrop_layer())
                    .child(self.render_pane_row(window, cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    // Grid view has no columns, so no header. Also none while "this
                                    // PC" has no results (off, no text, still building).
                                    .when(
                                        self.failed.is_none()
                                            && (self.search.mode
                                                || self.view_mode == ViewMode::Details)
                                            && !(self.search.global
                                                && self.search.results.is_none()),
                                        |d| d.child(self.render_header(cx)),
                                    )
                                    .child(self.render_list_appearing(window, cx))
                                    // The status row under the list (`status_chip.rs`, #528):
                                    // the preview pane beside it runs to the paper's bottom,
                                    // its divider and details with it.
                                    .children(self.render_status_row(cx)),
                            )
                            .children(self.render_preview_appearing(window, cx)),
                    )
                    .children((self.pane.split && self.pane.active).then(active_outline))
                    .children(searching.then(search_outline))
                    .children(self.render_toast_stack(cx)),
            )
            .children(self.render_floating(window, cx))
            .children(self.render_right_drag_listener(cx))
    }
}

impl Explorer {
    /// The pane's commands, reachable from anywhere in the pane and from its search box (which
    /// is drawn in the title row, outside the pane).
    pub(super) fn root_actions(
        el: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        el.on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::go_forward))
            .on_action(cx.listener(Self::go_up))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::focus_path_bar))
            .on_action(cx.listener(Self::focus_filter))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::focus_computer_search))
            .on_action(cx.listener(Self::toggle_search_mode))
            .on_action(cx.listener(Self::copy_as_path))
            .on_action(cx.listener(Self::add_to_shelf))
            .on_action(cx.listener(Self::toggle_hidden))
            .on_action(cx.listener(Self::copy_files))
            .on_action(cx.listener(Self::cut_files))
            .on_action(cx.listener(Self::paste_files))
            .on_action(cx.listener(Self::delete_files))
            .on_action(cx.listener(Self::delete_permanently))
            .on_action(cx.listener(Self::undo_file_op))
            .on_action(cx.listener(Self::redo_file_op))
            .on_action(cx.listener(Self::rename_file))
            .on_action(cx.listener(Self::rename_next))
            .on_action(cx.listener(Self::rename_prev))
            .on_action(cx.listener(Self::new_folder))
            .map(|d| Self::view_actions(d, cx))
            .on_action(cx.listener(Self::copy_to_peer))
            .on_action(cx.listener(Self::move_to_peer))
            .on_action(cx.listener(|this, _: &FocusOtherPane, _, cx| {
                if this.pane.split {
                    cx.emit(ExplorerEvent::FocusOtherPane);
                } else {
                    cx.propagate();
                }
            }))
    }

    /// Tests: whether the preview pane fit at the last render, and its width.
    #[cfg(test)]
    pub(crate) fn fit_for_test(&self) -> (bool, f32) {
        (
            self.measured.fit.preview,
            f32::from(self.measured.fit.preview_w),
        )
    }

    /// Space right of the paper: the window margin, and in a split tab's rightmost pane the
    /// shared preview too (the pane's box runs on under it).
    fn paper_margin_right(&self) -> Pixels {
        if self.pane.trailing {
            layout::paper_margin() + self.pane.reserve
        } else {
            layout::paper_margin()
        }
    }

    /// Tests: the paper's box and the top bar's width at the last render.
    #[cfg(test)]
    pub(crate) const fn widths_for_test(&self) -> (Pixels, Pixels) {
        (self.measured.paper_width, self.measured.bar_width)
    }

    /// Tests: how wide the preview pane may be dragged at the last render.
    #[cfg(test)]
    pub(crate) fn preview_room_for_test(&self) -> f32 {
        f32::from(layout::preview_room(&self.fit_input(
            self.measured.paper_width,
            self.measured.screen.0.width,
        )))
    }

    /// Decides whether the preview pane fits in `bar` (the pane's full width) in a window `window`
    /// wide. See [`layout::fit`].
    fn compute_fit(&self, bar: Pixels, window: Pixels) -> layout::Fit {
        layout::fit(&self.fit_input(bar, window))
    }

    /// This pane's narrowest list: a split tab's shared preview narrows before a side gets
    /// narrower than this.
    pub(crate) fn bare_list_width(&self) -> Pixels {
        layout::bare_list(&self.fit_input(self.measured.paper_width, self.measured.screen.0.width))
    }

    /// What [`layout::fit`] needs to know about this pane.
    pub(super) fn fit_input(&self, bar: Pixels, window: Pixels) -> layout::FitInput {
        let mut input = layout::FitInput {
            bar,
            window,
            details: self.view_mode == ViewMode::Details && !self.search.mode,
            checkboxes: self.display.show_checkboxes,
            columns_view: self.columns_active(),
            search: self.search.mode,
            // A split tab's preview pane is drawn once for the tab, not by each side.
            wants_preview: self.display.preview_pane && (!self.pane.split || self.columns_active()),
            preview_user: crate::prefs::preview_width(),
            parent_w: Self::parent_column_width(),
            current_w: crate::prefs::view_column_width(crate::prefs::ViewColumn::Current),
            location_w: crate::prefs::width(crate::prefs::Col::Location),
            col_w: crate::prefs::Col::ALL.map(|col| {
                // Search results always show modified and size.
                let on = match col {
                    crate::prefs::Col::Modified | crate::prefs::Col::Size => {
                        col.shown() || self.search.mode
                    }
                    crate::prefs::Col::Created => col.shown() && !self.search.mode,
                    _ => col.shown(),
                };
                on.then(|| crate::prefs::width(col))
            }),
        };
        // The parent column's width is shared by all panes: never more than this one leaves it.
        input.parent_w = input.parent_w.min(layout::parent_room(&input));
        input
    }

    /// Preview pane slides in from the right when it is turned on (not when a tab showing it is
    /// drawn again). Turning it off is instant: the list takes the room back at once, and animating
    /// the width would relayout every row on every frame.
    fn render_preview_appearing(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pane = self.render_preview_pane()?;
        let description = crate::a11y::active()
            .then(|| self.preview_a11y_description(cx))
            .flatten();
        Some(
            self.preview_cue
                .slide(
                    div()
                .id("preview-pane")
                .debug_selector(|| "preview-pane".to_owned())
                // A click here leaves the search box (and the path being edited), as one on the
                // list does; the preview itself takes no focus.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.cancel_path_edit(window, cx);
                    }),
                )
                .a11y(gpui::Role::Region, t!("settings.preview"))
                .when_some(
                    description,
                    gpui::StatefulInteractiveElement::aria_description,
                )
                .relative()
                .flex()
                .flex_none()
                .h_full()
                .child(pane)
                .child(self.preview_resize_handle(false, cx))
                // Drops land in this pane's folder here too, not only over the list: dragging
                // to the other side of a split shouldn't depend on missing its preview pane.
                .when_some(self.current_path().map(Path::to_path_buf), |d, here| {
                    accept_drops_into(d, here, cx)
                }),
                    window,
                    crate::motion::ease_out,
                    crate::motion::SLIDE_LG,
                    0.,
                )
                .into_any_element(),
        )
    }

    /// Split tab: the tab's one preview, drawn by the workspace at the tab's right end, showing
    /// this pane's item (the active side). `None` when this pane isn't the one it follows.
    pub(crate) fn render_shared_preview(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shared = self.pane.preview_host?;
        // The workspace draws this before the pane renders: catch up with the cursor now, so
        // switching sides never shows the other side's item for a frame.
        self.sync_preview(cx);
        // This pane's preview draws itself here (`PreviewProps::width` is the shared one's then):
        // one preview per pane, so switching sides shows the other side's own.
        let frame = || super::preview::preview_frame(shared.width);
        let contents = if self.quick_look.open {
            // Quick Look shows the item; the paper stays so neither side moves meanwhile.
            None
        } else if self.preview_shown() {
            // The column view previews in its own last column (when it has room for one).
            Some(
                frame()
                    .items_center()
                    .justify_center()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(t!("preview.in_last_column").to_string())
                    .into_any_element(),
            )
        } else {
            Some(self.side_preview(frame))
        };
        let description = crate::a11y::active()
            .then(|| self.preview_a11y_description(cx))
            .flatten();
        Some(
            self.preview_cue
                .slide(
                    div()
                .id("shared-preview")
                .debug_selector(|| "shared-preview".to_owned())
                // A click here leaves the search box, as one in the single-pane preview does.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.cancel_path_edit(window, cx);
                    }),
                )
                .a11y(gpui::Role::Region, t!("settings.preview"))
                .when_some(
                    description,
                    gpui::StatefulInteractiveElement::aria_description,
                )
                // It covers the end of the right pane's box: no hover or clicks reach the pane.
                .occlude()
                .relative()
                .size_full()
                .flex()
                .rounded(theme::r_paper())
                .bg(theme::paper())
                .shadow(theme::elev_2())
                .children(contents)
                .child(self.preview_resize_handle(true, cx))
                // Drops land in the folder of the side it shows.
                .when_some(self.current_path().map(Path::to_path_buf), |d, here| {
                    accept_drops_into(d, here, cx)
                }),
                    window,
                    crate::motion::ease_out,
                    crate::motion::SLIDE_LG,
                    0.,
                )
                .into_any_element(),
        )
    }

    /// The list. Choosing another layout brightens it in quickly from a dim start (never from
    /// blank, so no frame shows an empty pane). Folder and tab switches, search and refresh draw it
    /// at once: they must never wait on an animation.
    fn render_list_appearing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const FLOOR: f32 = 0.4;
        let list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.render_list(window, cx));
        // Styled in place from the cue's clock: the list is never wrapped, so a click made while
        // it brightens still lands.
        let Some(t) = self.view_cue.progress() else {
            return list.into_any_element();
        };
        window.request_animation_frame();
        list.opacity(FLOOR + (1. - FLOOR) * crate::motion::ease_out(t))
            .into_any_element()
    }
}

/// Background image covering the list paper, drawn underneath (gpui reads and decodes it in the
/// background). None if unset.
fn backdrop_layer() -> Option<impl IntoElement> {
    let (path, opacity) = theme::backdrop()?;
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(theme::r_paper())
            .overflow_hidden()
            .opacity(opacity)
            .child(
                gpui::img(path)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover),
            ),
    )
}

impl Explorer {
    /// Mouse back/forward over this pane go back in this pane; the window handles them everywhere
    /// else (sidebar, tab list, pages), so they stop here to move only once (#8). They act on release, like File Explorer
    /// and browsers (#497); a release that went to another window never reaches here.
    fn mouse_navigation(
        d: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        d.on_mouse_up(
            MouseButton::Navigate(NavigationDirection::Back),
            cx.listener(|this, _: &MouseUpEvent, w, cx| {
                cx.stop_propagation();
                this.go_back(&GoBack, w, cx);
            }),
        )
        .on_mouse_up(
            MouseButton::Navigate(NavigationDirection::Forward),
            cx.listener(|this, _: &MouseUpEvent, w, cx| {
                cx.stop_propagation();
                this.go_forward(&GoForward, w, cx);
            }),
        )
    }
}
