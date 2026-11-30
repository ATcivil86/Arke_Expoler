//! Small controls drawn the same way everywhere: the ghost button, the segmented control and the
//! key label. Each returns the styled element; the caller adds what it does (`on_click`), how a
//! screen reader names it and its tooltip, which differ from place to place.

use gpui::{Div, ElementId, Hsla, Pixels, SharedString, Stateful, div, prelude::*, svg};

use crate::assets::Icon;
use crate::theme;

/// How a [`ghost_button`] reads at rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ghost {
    /// Muted text, the text color on hover.
    Normal,
    /// Quieter, for an action set apart from the others (Clear beside Copy and Move).
    Quiet,
    /// Can't be used now: dimmed, no hover, no hand.
    Disabled,
}

/// A small button with no border or fill at rest, a subtle wash under the pointer: an optional
/// leading `icon` and an optional `label`. Its height is [`ghost_h`].
pub fn ghost_button(
    id: impl Into<ElementId>,
    icon: Option<Icon>,
    label: Option<SharedString>,
    look: Ghost,
) -> Stateful<Div> {
    let (text, icon_color) = match look {
        Ghost::Normal => (theme::text_muted(), theme::text_muted()),
        Ghost::Quiet => (theme::text_subtle(), theme::text_subtle()),
        Ghost::Disabled => (theme::text_disabled(), theme::text_disabled()),
    };
    let enabled = look != Ghost::Disabled;
    div()
        .id(id)
        .h(ghost_h())
        .px(ghost_pad())
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::s_4())
        .rounded(theme::r_4())
        .text_size(theme::fs_12())
        .text_color(text)
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(theme::wash_strong()).text_color(theme::text()))
        })
        .children(icon.map(|icon| {
            svg()
                .path(icon.path())
                .flex_none()
                .size(theme::icon_sm())
                .text_color(icon_color)
        }))
        .children(label.map(|label| div().min_w_0().truncate().child(label)))
}

/// A [`ghost_button`]'s height.
pub fn ghost_h() -> Pixels {
    theme::s_24()
}

/// A [`ghost_button`]'s padding before its icon: a row of them lines its icons up with what is
/// above when it starts this much further left.
pub fn ghost_pad() -> Pixels {
    theme::s_6()
}

/// The recessed track a segmented control's segments sit in, a little apart.
pub fn segmented_track() -> Div {
    div()
        .flex()
        .gap(theme::s_2())
        .p(theme::s_2())
        .rounded(theme::r_8())
        .bg(theme::segment_track())
}

/// A segment's corner radius: the track's less its padding, so the raised segment's corners run
/// parallel to the track's (outer - padding = inner).
pub fn segment_radius() -> Pixels {
    theme::r_8() - theme::s_2()
}

/// Styles `el` as one segment of a [`segmented_track`]: rounded inside the track, raised with the
/// text color while `on`, otherwise in `idle` text with a wash and the text color under the
/// pointer. The caller sets its size and content, and adds no hover of its own (it would replace
/// this one).
pub fn segment<E: Styled + InteractiveElement>(el: E, on: bool, idle: impl Into<Hsla>) -> E {
    let el = el.rounded(segment_radius());
    if on {
        el.bg(theme::segment_thumb())
            .shadow(theme::elev_thumb())
            .text_color(theme::text())
    } else {
        el.text_color(idle)
            .hover(|s| s.bg(theme::wash()).text_color(theme::text()))
    }
}

/// A key as a label ("Ctrl", "Shift+F2"): a subtle filled block, no outline.
pub fn keycap(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .px(theme::s_6())
        .rounded(theme::r_4())
        .bg(theme::wash_strong())
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .whitespace_nowrap()
        .child(text.into())
}
