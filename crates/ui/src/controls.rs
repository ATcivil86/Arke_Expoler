//! Small controls drawn the same way everywhere: buttons, the ghost button, the small ×, the
//! segmented control, the key label and the frame of a text box. Each returns the styled
//! element; the caller adds what it does (`on_click`), how a screen reader names it, its tooltip
//! and whether Tab stops at it (`keynav::KeyStop`), which differ from place to place.

use gpui::{
    App, Div, ElementId, Entity, Focusable as _, Hsla, Pixels, Rgba, SharedString, Stateful,
    Window, div, prelude::*, svg,
};

use crate::assets::Icon;
use crate::text_input::TextInput;
use crate::theme;

/// How much a [`button`] stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    /// The action a dialog, a step or a page is for, at most one in a group: filled with the
    /// accent, or with the danger color when it deletes something.
    Primary,
    /// Every other action: outlined.
    Standard,
    /// An action that shouldn't draw the eye (Skip, the context bar's actions): no outline or
    /// fill until pointed at.
    Quiet,
}

/// A [`button`]'s size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonSize {
    /// In pages, settings rows and bars: [`theme::h_ctl_sm`] high, 12 px text.
    Small,
    /// In dialogs and empty states: [`theme::h_ctl`] high (a text box's height), 14 px text.
    Regular,
}

/// How a [`button`] looks: one of [`Button::primary`], [`Button::standard`] and
/// [`Button::quiet`], small unless made [`Button::regular`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button {
    emphasis: Emphasis,
    size: ButtonSize,
    danger: bool,
    enabled: bool,
}

impl Button {
    /// Filled with the accent.
    pub const fn primary() -> Self {
        Self::new(Emphasis::Primary)
    }

    /// Outlined.
    pub const fn standard() -> Self {
        Self::new(Emphasis::Standard)
    }

    /// Text (and icon) only until pointed at.
    pub const fn quiet() -> Self {
        Self::new(Emphasis::Quiet)
    }

    const fn new(emphasis: Emphasis) -> Self {
        Self {
            emphasis,
            size: ButtonSize::Small,
            danger: false,
            enabled: true,
        }
    }

    /// The dialogs' size.
    #[must_use]
    pub const fn regular(self) -> Self {
        Self {
            size: ButtonSize::Regular,
            ..self
        }
    }

    /// While `danger`, the button deletes or removes something: a primary one is filled with
    /// the danger color, a standard one outlined and written in it, and a quiet one turns to it
    /// only under the pointer (a red icon sitting in a bar all the time draws the eye to the one
    /// button you least want to hit by accident).
    #[must_use]
    pub const fn danger(self, danger: bool) -> Self {
        Self { danger, ..self }
    }

    /// Unless `enabled`, the button can't be used now: dimmed, no hover, no hand. The caller
    /// leaves out its `on_click` then.
    #[must_use]
    pub const fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }

    /// Its height.
    pub fn height(self) -> Pixels {
        match self.size {
            ButtonSize::Small => theme::h_ctl_sm(),
            ButtonSize::Regular => theme::h_ctl(),
        }
    }
}

/// The group a [`button`] puts itself in, so its icon follows its hover.
const BUTTON_GROUP: &str = "arke-button";

/// A button with an optional leading `icon` and an optional `label`, in one of the [`Button`]
/// looks. They all share one radius ([`theme::r_8`]), one height and padding per size, and the
/// same states: a wash (or, filled, a lighter fill) under the pointer, a stronger one while
/// pressed, and the keyboard ring ([`crate::keynav::ring`]) while it has the focus from the
/// keyboard. An icon alone sits in a square.
pub fn button(
    id: impl Into<ElementId>,
    icon: Option<Icon>,
    label: Option<SharedString>,
    look: Button,
) -> Stateful<Div> {
    let h = look.height();
    let (pad, text_size) = match look.size {
        ButtonSize::Small => (theme::s_12(), theme::fs_12()),
        ButtonSize::Regular => (theme::s_16(), theme::fs_14()),
    };
    let Button {
        emphasis,
        danger,
        enabled,
        ..
    } = look;
    let primary = emphasis == Emphasis::Primary;
    // The color of the text (and of an icon), at rest and under the pointer.
    let (text, hover_text) = match (emphasis, danger) {
        _ if !enabled => (theme::text_disabled(), theme::text_disabled()),
        (Emphasis::Primary, _) => (theme::on_signal(), theme::on_signal()),
        (Emphasis::Standard, true) => (theme::danger(), theme::danger()),
        (Emphasis::Standard, false) => (theme::text(), theme::text()),
        (Emphasis::Quiet, true) => (theme::text_muted(), theme::danger()),
        (Emphasis::Quiet, false) => (theme::text_muted(), theme::text()),
    };
    // Beside text in the text color, an icon sits a step quieter, as in menus.
    let icon_color = if enabled && emphasis == Emphasis::Standard && !danger {
        theme::text_muted()
    } else {
        text
    };
    let has_icon = icon.is_some();
    let has_label = label.is_some();
    let el = div()
        .id(id)
        .group(BUTTON_GROUP)
        .h(h)
        // A little less room before an icon, so the icon and the text look centered.
        .when(has_label, |d| {
            d.px(if has_icon { pad - theme::s_4() } else { pad })
        })
        .when(!has_label, |d| d.w(h))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(theme::s_6())
        .rounded(theme::r_8())
        .whitespace_nowrap()
        .text_size(text_size)
        .text_color(text)
        .focus_visible(|s| s.shadow(crate::keynav::ring()));
    let el = match emphasis {
        Emphasis::Primary if enabled => el.bg(if danger {
            theme::danger()
        } else {
            theme::signal()
        }),
        Emphasis::Primary => el.bg(theme::wash_strong()),
        Emphasis::Standard => el.border_1().border_color(match (enabled, danger) {
            (false, _) => theme::line(),
            (true, true) => theme::danger(),
            (true, false) => theme::line_strong(),
        }),
        Emphasis::Quiet => el,
    };
    let el = if enabled && primary {
        el.cursor_pointer()
            .hover(|s| s.opacity(0.9))
            .active(|s| s.opacity(0.8))
    } else if enabled {
        let (hover, pressed) = if danger && emphasis == Emphasis::Standard {
            (theme::danger_surface(), theme::danger_surface())
        } else {
            (theme::wash(), theme::wash_strong())
        };
        el.cursor_pointer()
            .hover(move |s| s.bg(hover).text_color(hover_text))
            .active(move |s| s.bg(pressed))
    } else {
        el
    };
    el.children(icon.map(|icon| {
        svg()
            .path(icon.path())
            .flex_none()
            .size(theme::icon())
            .text_color(icon_color)
            .when(enabled && !primary, |s| {
                s.group_hover(BUTTON_GROUP, move |s| s.text_color(hover_text))
            })
    }))
    .children(label.map(|label| div().min_w_0().truncate().child(label)))
}

/// A [`button`] with only a label.
pub fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Button,
) -> Stateful<Div> {
    button(id, None, Some(label.into()), look)
}

/// The small × that clears a text box or takes an item off a list: a muted cross that gets a
/// wash under the pointer. The caller adds what it does and how a screen reader names it.
pub fn x_button(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .size(theme::s_20())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::r_4())
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash_strong()))
        .child(
            svg()
                .path(Icon::Close.path())
                .size(theme::icon_sm())
                .text_color(theme::text_muted()),
        )
}

/// The frame of a text box: a regular button's height, a hairline around a light wash at rest,
/// the paper inside the accent's line while it has the focus. The caller puts the [`TextInput`]
/// in it (or uses [`field`]) and sets its width. The placeholder's color is the input's own.
pub fn field_frame(focused: bool) -> Div {
    div()
        .h(theme::h_ctl())
        .px(theme::s_8())
        .flex()
        .items_center()
        .rounded(theme::r_8())
        .border_1()
        .when(focused, |d| {
            d.bg(theme::surface()).border_color(theme::signal_line())
        })
        .when(!focused, |d| {
            d.bg(theme::wash()).border_color(theme::line())
        })
}

/// `input` in a [`field_frame`].
pub fn field(input: &Entity<TextInput>, window: &Window, cx: &App) -> Div {
    field_frame(input.focus_handle(cx).is_focused(window)).child(input.clone())
}

/// A search box's fill and line (drawn with `border_1`): the surface inside the accent's line
/// while it has the focus; at rest a light wash whose line shows only once something is `typed`,
/// so an empty box sits quietly in its bar. The path bar wears the same, so the two read as the
/// same kind of field.
pub fn search_field(focused: bool, typed: bool) -> (Rgba, Rgba) {
    if focused {
        (theme::surface(), theme::signal_line())
    } else if typed {
        (theme::wash(), theme::line_strong())
    } else {
        (theme::wash(), theme::clear())
    }
}

/// The frame of a search box (a magnifier, the input, and an [`x_button`] once something is
/// typed): a [`field_frame`] colored as [`search_field`].
pub fn search_frame(focused: bool, typed: bool) -> Div {
    let (fill, line) = search_field(focused, typed);
    div()
        .h(theme::h_ctl())
        .pl(theme::s_12())
        .pr(theme::s_4())
        .flex()
        .items_center()
        .gap(theme::s_6())
        .rounded(theme::r_8())
        .border_1()
        .bg(fill)
        .border_color(line)
}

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

/// A key as a label ("Ctrl", "Shift+F2"): a subtle filled block, no outline. Everywhere a key is
/// shown on its own (Settings' shortcuts, View options, the hints along the palette's and Quick
/// Look's bottom edges); a menu's or the palette's shortcut column stays plain text, as in
/// Windows' menus.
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

#[cfg(test)]
mod tests {
    use gpui::{Context, IntoElement, Render, VisualTestContext, Window, div, prelude::*};

    use super::{Button, button, field_frame, text_button};
    use crate::assets::Icon;
    use crate::theme;

    /// One of each kind of button, and a text box's frame.
    struct Sampler;

    impl Render for Sampler {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let labelled = |id: &'static str, look: Button| {
                text_button(id, "Label", look).debug_selector(move || id.to_owned())
            };
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(labelled("primary", Button::primary()))
                .child(labelled("standard", Button::standard()))
                .child(labelled("quiet", Button::quiet().danger(true)))
                .child(labelled("disabled", Button::primary().enabled(false)))
                .child(labelled("regular", Button::standard().regular()))
                .child(
                    button("icon", Some(Icon::More), None, Button::quiet())
                        .debug_selector(|| "icon".to_owned()),
                )
                .child(
                    field_frame(false)
                        .w(theme::scaled_px(100.))
                        .debug_selector(|| "field".to_owned()),
                )
        }
    }

    fn near(a: gpui::Pixels, b: gpui::Pixels) -> bool {
        f32::from(a - b).abs() < 0.5
    }

    /// Every look is its size's height whatever it shows (an outline or none, enabled or not), an
    /// icon alone sits in a square, and a text box is as high as a dialog's buttons.
    #[gpui::test]
    fn buttons_of_a_size_line_up(cx: &mut gpui::TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Sampler);
        cx.run_until_parked();
        let bounds = |cx: &mut VisualTestContext, id: &'static str| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} is drawn"))
        };
        for id in ["primary", "standard", "quiet", "disabled"] {
            let h = bounds(cx, id).size.height;
            assert!(near(h, theme::h_ctl_sm()), "{id}: {h:?}");
        }
        let regular = bounds(cx, "regular").size.height;
        assert!(near(regular, theme::h_ctl()), "{regular:?}");
        let field = bounds(cx, "field").size.height;
        assert!(near(field, regular), "{field:?} / {regular:?}");
        let icon = bounds(cx, "icon").size;
        assert!(
            near(icon.width, icon.height) && near(icon.height, theme::h_ctl_sm()),
            "{icon:?}"
        );
    }
}
