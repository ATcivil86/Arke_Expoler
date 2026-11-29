//! Confirmation dialogs: before recycling (when enabled), on extension changes, and about name
//! conflicts before an operation runs as administrator.
//!
//! Covers the whole window like Quick Look. Enter confirms on the press and Space on the release
//! (like a button in Windows), Esc or clicking outside cancels. The dialog owns the keyboard while
//! it is open: nothing reaches the list behind it.
//! Permanent delete always asks here, so the Windows copy engine never shows its own prompt.

use std::path::PathBuf;

use gpui::{
    AnimationExt, App, ClickEvent, Context, FocusHandle, KeyBinding, SharedString, Window, actions,
    anchored, deferred, div, point, prelude::*, px,
};
use rust_i18n::t;

use super::Explorer;
use super::ops::OpFollowUp;
use crate::a11y::A11yExt as _;
use crate::shell::FileOp;
use crate::theme::{self, UiFont as _};

actions!(explorer, [ConfirmOk, ConfirmCancel]);

const CONTEXT: &str = "ConfirmDialog";

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", ConfirmOk, Some(CONTEXT)),
        KeyBinding::new("escape", ConfirmCancel, Some(CONTEXT)),
    ]);
}

/// Operation to run on confirm.
pub(crate) enum ConfirmAction {
    /// File operation (delete, rename); `follow` decides the selection afterwards
    Op(FileOp, OpFollowUp),
    /// Recycle `recycle` and permanently delete `purge`, which are where there is no Recycle
    /// Bin.
    NoBin {
        recycle: Vec<PathBuf>,
        purge: Vec<PathBuf>,
        follow: OpFollowUp,
    },
    /// Run this operation as administrator, its name conflicts settled with the answer chosen
    /// (`ConflictChoice::ANSWERS`).
    Elevate(Box<super::elevate::Pending>),
}

/// Why items to recycle would be deleted permanently instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoBinWhy {
    /// Their drive has no Recycle Bin (or it is turned off).
    NoBin,
    /// Each is bigger than its drive's Recycle Bin may hold.
    TooBig,
}

pub(crate) struct Confirm {
    title: SharedString,
    body: SharedString,
    ok: SharedString,
    /// Use the danger color for the confirm button (delete)
    danger: bool,
    /// Other answers, drawn as plain buttons between Cancel and the confirm button; choosing one
    /// runs the action with its number (the confirm button is 0). Empty for a yes or no question.
    alternatives: Vec<SharedString>,
    action: ConfirmAction,
    focus: FocusHandle,
    /// Space went down in the dialog: its release confirms.
    space_down: bool,
}

/// The confirmation dialog's own state: the one open and a cancelled one fading out. Only this
/// module changes it; tests see the fading one.
pub(crate) struct ConfirmDialog {
    /// Open confirmation dialog (before delete, extension change).
    open: Option<Confirm>,
    /// A cancelled confirmation fading out.
    pub(crate) closing: Option<crate::motion::Leaving<Confirm>>,
}

impl ConfirmDialog {
    pub(super) const fn new() -> Self {
        Self {
            open: None,
            closing: None,
        }
    }

    /// A confirmation is open (not one fading out).
    pub(super) const fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

impl Explorer {
    pub(super) fn ask(
        &mut self,
        title: String,
        body: String,
        ok: String,
        danger: bool,
        action: ConfirmAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.confirm_dialog.open = Some(Confirm {
            title: title.into(),
            body: body.into(),
            ok: ok.into(),
            danger,
            alternatives: Vec::new(),
            action,
            focus,
            space_down: false,
        });
        cx.notify();
    }

    /// Always ask before a permanent delete (replaces the Windows prompt).
    pub(super) fn ask_delete_permanently(
        &mut self,
        paths: Vec<PathBuf>,
        follow: OpFollowUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let body = match paths.as_slice() {
            [one] => t!(
                "recycle.confirm_purge_one",
                name = one
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            ),
            many => t!(
                "recycle.confirm_purge_many",
                count = arke_core::format::format_count(many.len())
            ),
        }
        .into_owned();
        self.ask(
            t!("recycle.confirm_purge_title").into_owned(),
            body,
            t!("recycle.purge").into_owned(),
            true,
            ConfirmAction::Op(
                FileOp::Delete {
                    paths,
                    recycle: false,
                },
                follow,
            ),
            window,
            cx,
        );
    }

    /// Some items to recycle can't go to the Recycle Bin: where Windows has none (network share,
    /// USB stick), or too big for it. They would be deleted permanently, so ask like a permanent
    /// delete, naming why.
    pub(super) fn ask_no_recycle_bin(
        &mut self,
        recycle: Vec<PathBuf>,
        purge: Vec<PathBuf>,
        why: NoBinWhy,
        follow: OpFollowUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = |path: &PathBuf| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        let count = arke_core::format::format_count(purge.len());
        let mut body = match (why, purge.as_slice()) {
            (NoBinWhy::NoBin, [one]) => t!("confirm.no_bin_one", name = name(one)),
            (NoBinWhy::NoBin, _) => t!("confirm.no_bin_many", count = count),
            (NoBinWhy::TooBig, [one]) => t!("confirm.too_big_one", name = name(one)),
            (NoBinWhy::TooBig, _) => t!("confirm.too_big_many", count = count),
        }
        .into_owned();
        if !recycle.is_empty() {
            body.push_str(&t!("confirm.gap"));
            body.push_str(&tn!("confirm.no_bin_others", recycle.len()));
        }
        self.ask(
            t!("recycle.confirm_purge_title").into_owned(),
            body,
            t!("recycle.purge").into_owned(),
            true,
            ConfirmAction::NoBin {
                recycle,
                purge,
                follow,
            },
            window,
            cx,
        );
    }

    /// Asks about the items a recycle kept back as too big for the Recycle Bin (`too_big_ask`):
    /// Delete removes exactly those, permanently; Cancel leaves them. Called during render, since
    /// the dialog takes focus, and only once no other dialog is open.
    pub(super) fn poll_too_big_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_dialog.open.is_some() {
            return;
        }
        let Some((purge, follow)) = self.too_big_ask.take() else {
            return;
        };
        self.ask_no_recycle_bin(Vec::new(), purge, NoBinWhy::TooBig, follow, window, cx);
    }

    /// Asks how to settle the names that are taken in the destination of an operation about to
    /// run as administrator (`elevate_ask`, #586): Keep both (the confirm button), Skip or
    /// Replace, for all of them at once, or Cancel. Called during render, since the dialog takes
    /// focus, and only once no other dialog is open.
    pub(super) fn poll_elevate_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_dialog.open.is_some() {
            return;
        }
        let Some(pending) = self.elevate_ask.take() else {
            return;
        };
        let (title, body) = pending.question();
        self.ask(
            title,
            body,
            t!("elevate.keep_both").into_owned(),
            false,
            ConfirmAction::Elevate(pending),
            window,
            cx,
        );
        if let Some(open) = &mut self.confirm_dialog.open {
            open.alternatives = vec![
                t!("elevate.skip").into_owned().into(),
                t!("elevate.replace").into_owned().into(),
            ];
        }
    }

    /// Ask once before recycling (when "Confirm before deleting" is on).
    pub(super) fn ask_recycle(
        &mut self,
        paths: Vec<PathBuf>,
        follow: OpFollowUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let body = match paths.as_slice() {
            [one] => t!(
                "confirm.recycle_one",
                name = one
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            ),
            many => t!("confirm.recycle_many", count = many.len()),
        }
        .into_owned();
        self.ask(
            t!("confirm.recycle_title").into_owned(),
            body,
            t!("confirm.recycle_ok").into_owned(),
            true,
            ConfirmAction::Op(
                FileOp::Delete {
                    paths,
                    recycle: true,
                },
                follow,
            ),
            window,
            cx,
        );
    }

    /// Extension changed: ask once, like Explorer, since the file may no longer open.
    pub(super) fn ask_extension_change(
        &mut self,
        path: PathBuf,
        new_name: String,
        follow: OpFollowUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask(
            t!("confirm.ext_title").into_owned(),
            t!("confirm.ext_body", name = new_name.as_str()).into_owned(),
            t!("confirm.ext_ok").into_owned(),
            false,
            ConfirmAction::Op(FileOp::Rename { path, new_name }, follow),
            window,
            cx,
        );
    }

    fn confirm_ok(&mut self, _: &ConfirmOk, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_answer(0, window, cx);
    }

    /// Runs the open dialog's action with answer `answer`: 0 for the confirm button, then the
    /// alternatives in order.
    fn confirm_answer(&mut self, answer: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm_dialog.open.take() else {
            return;
        };
        window.focus(&self.list_focus, cx);
        match confirm.action {
            ConfirmAction::Op(op, follow) => self.run_op(op, follow, cx),
            ConfirmAction::Elevate(pending) => {
                if let Some(choice) = super::elevate::ConflictChoice::ANSWERS.get(answer) {
                    self.elevate_decided(&pending, *choice, cx);
                }
            }
            ConfirmAction::NoBin {
                recycle,
                purge,
                follow,
            } => {
                let purge_follow = super::ops::OpFollowUp::purge_part(&follow);
                if !recycle.is_empty() {
                    let follow = follow.recycled(recycle.len());
                    self.run_op(
                        FileOp::Delete {
                            paths: recycle,
                            recycle: true,
                        },
                        follow,
                        cx,
                    );
                }
                self.run_op(
                    FileOp::Delete {
                        paths: purge,
                        recycle: false,
                    },
                    purge_follow,
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Space presses the dialog's confirm button, which acts on the release. The press is kept
    /// from the list behind (Quick Look) and only counts if it began here.
    fn confirm_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "space"
            && !event.keystroke.modifiers.modified()
            && let Some(confirm) = self.confirm_dialog.open.as_mut()
        {
            confirm.space_down = true;
            cx.stop_propagation();
        }
    }

    /// The release of a Space that went down in the dialog confirms.
    fn confirm_key_up(
        &mut self,
        event: &gpui::KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "space" {
            return;
        }
        if let Some(confirm) = self.confirm_dialog.open.as_mut()
            && std::mem::take(&mut confirm.space_down)
        {
            cx.stop_propagation();
            self.confirm_ok(&ConfirmOk, window, cx);
        }
    }

    /// Cancel (Esc, the button, clicking outside): the dialog fades out. Confirming closes it at
    /// once, since the operation starts right away.
    fn confirm_cancel(&mut self, _: &ConfirmCancel, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(confirm) = self.confirm_dialog.open.take() {
            crate::motion::Leaving::start(
                self,
                confirm,
                |this| &mut this.confirm_dialog.closing,
                cx,
            );
            window.focus(&self.list_focus, cx);
            cx.notify();
        }
    }

    /// Whether a confirmation is open (tests).
    #[cfg(test)]
    pub(crate) fn confirm_title(&self) -> Option<String> {
        self.confirm_dialog
            .open
            .as_ref()
            .map(|c| c.title.to_string())
    }

    /// The open confirmation's text (tests).
    #[cfg(test)]
    pub(crate) fn confirm_body(&self) -> Option<String> {
        self.confirm_dialog
            .open
            .as_ref()
            .map(|c| c.body.to_string())
    }

    pub(super) fn render_confirm(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let viewport = window.viewport_size();
        if let Some(confirm) = &self.confirm_dialog.open {
            return Some(Self::confirm_dialog(confirm, None, viewport, cx));
        }
        // A cancelled dialog fading out. Its buttons and veil act on the open dialog, which is
        // already gone, so they do nothing meanwhile.
        let ghost = self.confirm_dialog.closing.as_ref()?;
        Some(Self::confirm_dialog(
            &ghost.value,
            Some(ghost.id("confirm-leave")),
            viewport,
            cx,
        ))
    }

    /// The veil and the dialog: entering, or (`leaving`: the ghost's animation id) fading out.
    #[expect(
        clippy::too_many_lines,
        reason = "the veil and the dialog are one element tree"
    )]
    fn confirm_dialog(
        confirm: &Confirm,
        leaving: Option<gpui::ElementId>,
        viewport: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let out = leaving.is_some();
        // The veil covers the whole window (sidebar, tabs and title bar too) and, while the
        // dialog is open, takes every press, hover and wheel turn, so nothing behind it can be
        // clicked or changed (#368). Fading out, it lets them through like Quick Look's.
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("confirm-veil")
                    .when(!out, |d| {
                        d.occlude().on_scroll(|_, _, cx| cx.stop_propagation())
                    })
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(theme::veil())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.confirm_cancel(&ConfirmCancel, window, cx);
                    }))
                    .child(
                        div()
                            .id("confirm")
                            .a11y(gpui::Role::AlertDialog, confirm.title.clone())
                            .aria_description(confirm.body.clone())
                            .key_context(CONTEXT)
                            .track_focus(&confirm.focus)
                            .on_action(cx.listener(Self::confirm_ok))
                            .on_action(cx.listener(Self::confirm_cancel))
                            .on_key_down(cx.listener(Self::confirm_key_down))
                            .on_key_up(cx.listener(Self::confirm_key_up))
                            .w(crate::theme::scaled_px(420.))
                            .p(theme::s_20())
                            .flex()
                            .flex_col()
                            .gap(theme::s_12())
                            .rounded(theme::r_12())
                            .bg(theme::overlay())
                            .shadow(theme::elev_3())
                            .ui_font()
                            .text_size(theme::fs_14())
                            .text_color(theme::text())
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .text_size(theme::fs_15())
                                    .font_weight(theme::FW_STRONG)
                                    .child(confirm.title.clone()),
                            )
                            .child(
                                div()
                                    .text_color(theme::text_muted())
                                    .child(confirm.body.clone()),
                            )
                            .child(
                                div()
                                    .pt(theme::s_8())
                                    .flex()
                                    .flex_wrap()
                                    .justify_end()
                                    .gap(theme::s_8())
                                    .child(
                                        dialog_button(
                                            "confirm-cancel",
                                            t!("confirm.cancel").into_owned().into(),
                                            false,
                                            false,
                                        )
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                                this.confirm_cancel(&ConfirmCancel, window, cx);
                                            }),
                                        ),
                                    )
                                    .children(confirm.alternatives.iter().enumerate().map(
                                        |(ix, label)| {
                                            let answer = ix + 1;
                                            dialog_button(
                                                ("confirm-answer", answer),
                                                label.clone(),
                                                false,
                                                false,
                                            )
                                            .debug_selector(move || {
                                                format!("confirm-answer-{answer}")
                                            })
                                            .on_click(
                                                cx.listener(
                                                    move |this, _: &ClickEvent, window, cx| {
                                                        this.confirm_answer(answer, window, cx);
                                                    },
                                                ),
                                            )
                                        },
                                    ))
                                    .child(
                                        dialog_button(
                                            "confirm-ok",
                                            confirm.ok.clone(),
                                            true,
                                            confirm.danger,
                                        )
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                                this.confirm_ok(&ConfirmOk, window, cx);
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .with_animation(
                        leaving.unwrap_or_else(|| gpui::ElementId::Name("confirm-appear".into())),
                        if out {
                            crate::motion::exit()
                        } else {
                            crate::motion::enter()
                        },
                        move |el, t| {
                            if out {
                                crate::motion::slide_out(el, t, 0., 0.)
                            } else {
                                crate::motion::slide_in(el, t, 0., 0.)
                            }
                        },
                    ),
            ),
        )
        .with_priority(2)
        .into_any_element()
    }
}

/// Dialog button: primary uses the accent color (danger for delete), the others are outlined.
fn dialog_button(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    primary: bool,
    danger: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .a11y_button(label.clone())
        .h(theme::h_ctl())
        .px(theme::s_16())
        .flex()
        .items_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(primary && danger, |d| {
            d.bg(theme::danger()).text_color(theme::on_signal())
        })
        .when(primary && !danger, |d| {
            d.bg(theme::signal()).text_color(theme::on_signal())
        })
        .when(!primary, |d| {
            d.border_1()
                .border_color(theme::line_strong())
                .hover(|s| s.bg(theme::wash()))
        })
        .child(label)
}

/// Whether a rename changes the extension (folders and case-only changes don't count).
pub(crate) fn extension_changed(old: &str, new: &str) -> bool {
    let ext = |name: &str| {
        name.rfind('.')
            .filter(|&dot| dot > 0)
            .map(|dot| name[dot + 1..].to_lowercase())
    };
    ext(old) != ext(new)
}

#[cfg(test)]
mod tests {
    use super::extension_changed;

    #[test]
    fn detects_extension_changes() {
        assert!(extension_changed("report.docx", "report.pdf"));
        assert!(extension_changed("report.docx", "report"));
        assert!(extension_changed("notes", "notes.txt"));
        assert!(!extension_changed("report.docx", "new report.docx"));
        assert!(!extension_changed("a.TXT", "b.txt"), "case doesn't count");
        assert!(
            !extension_changed(".gitignore", ".env"),
            "a leading dot is not an extension"
        );
    }
}
