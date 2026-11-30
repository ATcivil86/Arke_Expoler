//! Quick Look's video player (#37). A video Quick Look shows is played in the video host
//! (`video_host.rs`, through [`crate::shell::Shell::open_video`]); its frames come back as a ring
//! of shared textures GPUI draws as a surface, letterboxed on the stage.
//!
//! - It starts playing, with sound, when Quick Look shows the video; moving to another item or
//!   closing Quick Look closes it in the host. Nothing of this runs while no video is shown.
//! - Until the first frame arrives, and for good when the video can't be played here (no codec,
//!   another graphics adapter, the host crashed), the stage shows what it showed before: the
//!   poster frame and the details. A failure adds a short note and Open.
//! - The UI thread never waits for the host: commands are queued, and reports arrive on a task
//!   that takes everything that came meanwhile at once, so a burst of frames costs one redraw.
//! - K plays and pauses (Space keeps closing Quick Look), Left and Right seek by [`SEEK_STEP`]
//!   seconds; the bar under the picture has the same and the volume.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arke_core::Entry;
use arke_core::filetype::{FileKind, file_kind};
use gpui::{AnyElement, ClickEvent, Context, Pixels, div, prelude::*};
use rust_i18n::t;

use super::{Explorer, Preview, floating, open_button};
use crate::assets::Icon;
use crate::theme;
use crate::video_host::{Command, PlayState, Report, VideoSession};

/// Left and Right seek by this many seconds.
pub(crate) const SEEK_STEP: f64 = 5.;

/// The video Quick Look plays (or tried to), with its session in the host.
pub(super) struct VideoView {
    pub(super) path: PathBuf,
    /// `None` once it failed (the host was told to close it).
    session: Option<VideoSession>,
    status: Status,
    /// Takes the session's reports to the UI thread; dropped with the view.
    _reports: Option<gpui::Task<()>>,
    seek_drag: Rc<Cell<bool>>,
    volume_drag: Rc<Cell<bool>>,
}

enum Status {
    /// Videos can't be played here at all: Quick Look shows what it showed before, with no note.
    Unavailable,
    /// The host is opening it; the poster frame shows meanwhile.
    Opening,
    Ready(Playback),
    /// It can't be played here: the poster frame and a note.
    Failed,
}

struct Playback {
    texture: gpui::SharedTexture,
    /// A frame has arrived; until then the poster frame stays.
    shown: bool,
    position: f64,
    duration: Option<f64>,
    has_audio: bool,
    state: PlayState,
}

/// What the player shows, for tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoShown {
    Unavailable,
    Opening,
    /// Ready, before its first frame.
    Waiting,
    Playing,
    Paused,
    Ended,
    Failed,
}

/// The volume and mute the next video starts with: what the last one was left at, in this
/// window.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sound {
    pub(super) volume: f64,
    pub(super) muted: bool,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: 1.,
            muted: false,
        }
    }
}

/// Whether Quick Look plays this item: a local video with content (an online-only file isn't
/// downloaded by looking at it, and servers' files aren't Windows').
fn plays(path: &Path, entry: &Entry) -> bool {
    file_kind(entry) == FileKind::Video
        && !entry.is_dir_like()
        && !entry.is_cloud_placeholder()
        && entry.size > 0
        && !arke_core::remote::is_remote(path)
}

/// `seconds` as the time Quick Look's details show lengths in.
fn clock(seconds: f64) -> String {
    arke_core::media_info::format_duration((seconds.max(0.) * 1000.) as u64)
}

impl Explorer {
    /// Called on every render: starts the video Quick Look shows, or closes the one it no longer
    /// shows. Compares two paths when nothing changed.
    pub(in crate::explorer) fn sync_video(&mut self, cx: &mut Context<Self>) {
        let wanted = self
            .preview
            .as_ref()
            .filter(|_| self.quick_look.open)
            .filter(|p| plays(&p.path, &p.entry))
            .map(|p| p.path.as_path());
        let current = self.previewer.video.as_ref().map(|v| v.path.as_path());
        if wanted == current {
            return;
        }
        let wanted = wanted.map(Path::to_path_buf);
        // Closes the one before, in the host too.
        self.previewer.video = None;
        if let Some(path) = wanted {
            self.start_video(path, cx);
        }
    }

    fn start_video(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let scale = self.measured.screen.1;
        let device = |v: Pixels| (f32::from(v) * scale).ceil().max(1.) as u32;
        let max = (device(theme::ql_max_w()), device(theme::ql_max_h()));
        let Some(session) = self.services.shell.open_video(&path, max) else {
            self.previewer.video = Some(VideoView {
                path,
                session: None,
                status: Status::Unavailable,
                _reports: None,
                seek_drag: Rc::default(),
                volume_drag: Rc::default(),
            });
            return;
        };
        // File Explorer's and Photos' way: it plays at once, with sound.
        let sound = self.previewer.sound;
        if sound.volume < 1. {
            session.send(Command::Volume {
                level: sound.volume,
            });
        }
        if sound.muted {
            session.send(Command::Mute { muted: true });
        }
        session.send(Command::Play);
        let (id, reports) = (session.id, session.reports.clone());
        let task = cx.spawn(async move |this, cx| {
            while let Ok(first) = reports.recv_async().await {
                let mut batch = vec![first];
                batch.extend(reports.try_iter());
                if this
                    .update(cx, |this, cx| this.video_reports(id, batch, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.previewer.video = Some(VideoView {
            path,
            session: Some(session),
            status: Status::Opening,
            _reports: Some(task),
            seek_drag: Rc::default(),
            volume_drag: Rc::default(),
        });
    }

    /// Reports from session `id`, in order; one redraw for all of them.
    fn video_reports(&mut self, id: u64, reports: Vec<Report>, cx: &mut Context<Self>) {
        let Some(view) = self
            .previewer
            .video
            .as_mut()
            .filter(|v| v.session.as_ref().is_some_and(|s| s.id == id))
        else {
            return;
        };
        let mut failed = false;
        for report in reports {
            match (report, &mut view.status) {
                (
                    Report::Opened {
                        width,
                        height,
                        duration,
                        has_audio,
                        handles,
                        ..
                    },
                    status @ Status::Opening,
                ) => {
                    if let Some(session) = &view.session {
                        session.keep_handles(&handles);
                    }
                    *status = Status::Ready(Playback {
                        texture: gpui::SharedTexture {
                            id,
                            handles: Arc::from(handles),
                            index: 0,
                            width,
                            height,
                        },
                        shown: false,
                        position: 0.,
                        duration,
                        has_audio,
                        // Asked to play as it opened.
                        state: PlayState::Playing,
                    });
                }
                (Report::Opened { handles, .. }, _) => {
                    // Not expected twice; its handles are closed with the session all the same.
                    if let Some(session) = &view.session {
                        session.keep_handles(&handles);
                    }
                }
                (
                    Report::Frame {
                        index, position, ..
                    },
                    Status::Ready(play),
                ) => {
                    play.texture.index = index;
                    play.shown = true;
                    play.position = position;
                }
                (Report::State { state, .. }, Status::Ready(play)) => {
                    play.state = state;
                    if state == PlayState::Ended {
                        play.position = play.duration.unwrap_or(play.position);
                    }
                }
                (Report::Error { text, .. }, _) => {
                    log::info!("video {}: {text}", view.path.display());
                    failed = true;
                    break;
                }
                _ => {}
            }
        }
        if failed {
            view.status = Status::Failed;
            // Closes it in the host (if it still runs) and its textures here. The reports end
            // with it.
            view.session = None;
        }
        cx.notify();
    }

    /// The video Quick Look plays, when it is ready.
    fn playing_video(&mut self) -> Option<(&VideoSession, &mut Playback)> {
        if !self.quick_look.open {
            return None;
        }
        let view = self.previewer.video.as_mut()?;
        let Status::Ready(play) = &mut view.status else {
            return None;
        };
        Some((view.session.as_ref()?, play))
    }

    /// K, the play button and a click on the picture: plays or pauses (from the start again
    /// after the end). Returns whether there was a video to do it to.
    pub(in crate::explorer) fn video_toggle_play(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((session, play)) = self.playing_video() else {
            return false;
        };
        if play.state == PlayState::Playing {
            session.send(Command::Pause);
            play.state = PlayState::Paused;
        } else {
            session.send(Command::Play);
            play.state = PlayState::Playing;
        }
        cx.notify();
        true
    }

    /// Left and Right: back or forward by `seconds`. Returns whether there was a video to seek.
    pub(in crate::explorer) fn video_seek_by(
        &mut self,
        seconds: f64,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((_, play)) = self.playing_video() else {
            return false;
        };
        let to = play.position + seconds;
        self.video_seek_to(to, cx);
        true
    }

    /// Goes to `seconds` from the start, within the video.
    fn video_seek_to(&mut self, seconds: f64, cx: &mut Context<Self>) {
        let Some((session, play)) = self.playing_video() else {
            return;
        };
        let to = match play.duration {
            Some(duration) => seconds.clamp(0., duration),
            None => seconds.max(0.),
        };
        session.send(Command::Seek { seconds: to });
        play.position = to;
        if play.state == PlayState::Ended {
            play.state = PlayState::Paused;
        }
        cx.notify();
    }

    /// The volume slider: `level` 0 to 1; moving it up unmutes.
    fn video_set_volume(&mut self, level: f64, cx: &mut Context<Self>) {
        let level = level.clamp(0., 1.);
        let unmute = self.previewer.sound.muted && level > 0.;
        let Some((session, _)) = self.playing_video() else {
            return;
        };
        session.send(Command::Volume { level });
        if unmute {
            session.send(Command::Mute { muted: false });
        }
        self.previewer.sound.volume = level;
        if unmute {
            self.previewer.sound.muted = false;
        }
        cx.notify();
    }

    fn video_toggle_mute(&mut self, cx: &mut Context<Self>) {
        let muted = !self.previewer.sound.muted;
        let Some((session, _)) = self.playing_video() else {
            return;
        };
        session.send(Command::Mute { muted });
        self.previewer.sound.muted = muted;
        cx.notify();
    }

    /// The ready video of `preview`, if Quick Look plays it.
    fn ready_video(&self, preview: &Preview) -> Option<(&VideoView, &Playback)> {
        let view = self
            .previewer
            .video
            .as_ref()
            .filter(|v| v.path == preview.path)?;
        match &view.status {
            Status::Ready(play) => Some((view, play)),
            _ => None,
        }
    }

    /// Whether Quick Look's bottom bar shows the player's keys.
    pub(super) fn video_keys_shown(&self, preview: &Preview) -> bool {
        self.ready_video(preview).is_some()
    }

    /// The stage while the video plays: its frame, letterboxed, and the control bar. `None`
    /// before the first frame and when it isn't played, so the poster frame shows.
    pub(super) fn video_player(
        &self,
        preview: &Preview,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (view, play) = self.ready_video(preview)?;
        if !play.shown {
            return None;
        }
        let picture = gpui::surface(play.texture.clone())
            .absolute()
            .top_0()
            .left_0()
            .size_full();
        Some(
            div()
                .id("ql-video")
                .debug_selector(|| "ql-video".into())
                .relative()
                .size_full()
                // Black around the picture on every side, like a player's letterbox.
                .bg(gpui::black())
                .overflow_hidden()
                .cursor_pointer()
                .child(picture)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.video_toggle_play(cx);
                }))
                .child(self.video_controls(view, play, cx))
                .into_any_element(),
        )
    }

    /// The bar over the bottom of the picture: play or pause, the time, the seek bar, the length,
    /// and the sound.
    fn video_controls(
        &self,
        view: &VideoView,
        play: &Playback,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let playing = play.state == PlayState::Playing;
        let (icon, tip) = if playing {
            (Icon::Pause, t!("preview.video_pause"))
        } else {
            (Icon::PlayBadge, t!("preview.video_play"))
        };
        let fraction = play
            .duration
            .filter(|d| *d > 0.)
            .map_or(0., |d| (play.position / d) as f32);
        let this = cx.entity().downgrade();
        let seek: crate::slider::OnSlide = Rc::new(move |fraction: f32, _, cx: &mut gpui::App| {
            let _ = this.update(cx, |this, cx| {
                let duration = this
                    .playing_video()
                    .and_then(|(_, play)| play.duration)
                    .unwrap_or(0.);
                this.video_seek_to(f64::from(fraction) * duration, cx);
            });
        });
        let width = (self.look_area().width - theme::s_24() * 2.).min(theme::scaled_px(720.));
        let pill = div()
            .id("ql-video-controls")
            .debug_selector(|| "ql-video-controls".into())
            .w(width)
            .child(crate::explorer::ghost_button(
                "ql-video-play",
                icon,
                true,
                format!("{tip} (K)"),
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.video_toggle_play(cx);
                }),
            ))
            .child(div().flex_none().child(clock(play.position)))
            .child(
                crate::slider::slider(fraction, Rc::clone(&view.seek_drag), seek)
                    .flex_1()
                    .min_w(theme::scaled_px(48.)),
            )
            .child(
                div()
                    .flex_none()
                    .child(play.duration.map_or_else(|| "--:--".to_owned(), clock)),
            );
        let pill = if play.has_audio {
            let sound = self.previewer.sound;
            let (icon, tip) = if sound.muted {
                (Icon::VolumeMuted, t!("preview.video_unmute"))
            } else {
                (Icon::Volume, t!("preview.video_mute"))
            };
            let this = cx.entity().downgrade();
            let volume: crate::slider::OnSlide =
                Rc::new(move |fraction: f32, _, cx: &mut gpui::App| {
                    let _ = this.update(cx, |this, cx| {
                        this.video_set_volume(f64::from(fraction), cx);
                    });
                });
            let level = if sound.muted { 0. } else { sound.volume as f32 };
            pill.child(div().w(theme::s_4()))
                .child(crate::explorer::ghost_button(
                    "ql-video-mute",
                    icon,
                    true,
                    tip,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.video_toggle_mute(cx)),
                ))
                .child(
                    crate::slider::slider(level, Rc::clone(&view.volume_drag), volume)
                        .flex_none()
                        .w(theme::scaled_px(80.)),
                )
        } else {
            pill
        };
        floating(pill, false)
    }

    /// The note over the poster frame of a video that can't be played here, with Open.
    pub(super) fn video_note(
        &self,
        preview: &Preview,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self
            .previewer
            .video
            .as_ref()
            .filter(|v| v.path == preview.path)?;
        if !matches!(view.status, Status::Failed) {
            return None;
        }
        Some(floating(
            div()
                .id("ql-video-note")
                .debug_selector(|| "ql-video-note".into())
                .child(
                    div()
                        .pl(theme::s_12())
                        .pr(theme::s_8())
                        .child(t!("preview.video_cant_play").into_owned()),
                )
                .child(open_button(
                    "ql-video-open",
                    false,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.look_open(cx)),
                )),
            false,
        ))
    }

    /// Tests: what the player shows (`None`: no video).
    #[cfg(test)]
    pub(crate) fn video_shown_for_test(&self) -> Option<VideoShown> {
        let view = self.previewer.video.as_ref()?;
        Some(match &view.status {
            Status::Unavailable => VideoShown::Unavailable,
            Status::Opening => VideoShown::Opening,
            Status::Ready(play) if !play.shown => VideoShown::Waiting,
            Status::Ready(play) => match play.state {
                PlayState::Playing => VideoShown::Playing,
                PlayState::Paused => VideoShown::Paused,
                PlayState::Ended => VideoShown::Ended,
            },
            Status::Failed => VideoShown::Failed,
        })
    }

    /// Tests: the position the player shows, in seconds.
    #[cfg(test)]
    pub(crate) fn video_position_for_test(&self) -> Option<f64> {
        match &self.previewer.video.as_ref()?.status {
            Status::Ready(play) => Some(play.position),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Times read like the details' lengths.
    #[test]
    fn clock_reads_like_lengths() {
        assert_eq!(clock(0.), arke_core::media_info::format_duration(0));
        assert_eq!(clock(65.4), arke_core::media_info::format_duration(65_400));
        assert_eq!(clock(-1.), arke_core::media_info::format_duration(0));
    }
}
