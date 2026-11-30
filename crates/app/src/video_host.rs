//! Videos playing in Quick Look (#37) are decoded in a separate process, `arke.exe --video-host`:
//! the decoders Windows picks may be anyone's (Store codec extensions, codec packs), and they must
//! never load into Arke. The host runs Media Foundation's media engine (`arke_platform`'s
//! `windows/video.rs`), which decodes on the GPU and plays the sound; each new frame is copied into
//! a ring of textures shared with Arke, which GPUI draws as a surface (`gpui::SharedTexture`).
//!
//! - The host starts when a video is first previewed (on a thread of its own, never the UI's), plays
//!   one video at a time, and exits after [`IDLE`] without one; the next video starts another.
//! - A host that crashes, or doesn't answer an open within [`OPEN_TIMEOUT`], ends that video with
//!   an error: Quick Look falls back to the video's poster frame, and Arke carries on.
//! - Hosts belong to a job object that ends them when Arke ends.
//!
//! # Protocol
//!
//! One JSON object per line over the host's stdin and stdout ([`Command`], [`Report`]).
//!
//! Arke → host: `open` (path, Arke's adapter LUID and process id, the largest frame worth making),
//! then `play`, `pause`, `seek` (seconds), `volume` (0 to 1), `mute`, and `close`. Commands after
//! an `open` are for that video; an `open` replaces whatever was playing.
//!
//! Host → Arke, each naming the session its `open` gave: `opened` (frame size, length, whether it
//! has sound, and the ring's texture handles, already duplicated into Arke's process), `frame`
//! (which texture of the ring holds the newest frame, and the position in seconds), `state`
//! (playing, paused, ended), `error` (a line for the log; Quick Look shows its own words), and
//! `closed`.
//!
//! The handles in `opened` are Arke's to close ([`VideoSession`] does it once the video is done
//! with), also for an `opened` that arrives after Arke moved on.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::platform::sys::{VideoEvent, VideoOpenRequest, VideoPlayer};

/// Starts arke.exe as the video host only: no window, no tray, no settings.
pub(crate) const HOST_ARG: &str = "--video-host";
/// The host exits after this long without a video.
const IDLE: Duration = Duration::from_secs(60);
/// Longest an open may take before the host counts as stuck and is ended (the host itself gives
/// up loading after 10 s).
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
/// After the host failed to start, how long before trying again.
const SPAWN_COOLDOWN: Duration = Duration::from_secs(60);
/// How often the host looks for a new frame while playing (and for a while after a command,
/// so a seek while paused shows its frame at once).
const TICK: Duration = Duration::from_millis(4);
/// ... and while paused.
const PAUSED_TICK: Duration = Duration::from_millis(50);
/// How long after a command the host keeps looking for frames at [`TICK`].
const BUSY: Duration = Duration::from_secs(1);

// ───────────────────────── Protocol ─────────────────────────

/// What Arke asks of the host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub(crate) enum Command {
    /// Plays `path` (paused until `play`), replacing what was open. `adapter` is the LUID of the
    /// adapter Arke renders with, `pid` Arke's process; frames are made no larger than
    /// `max_width` × `max_height`.
    Open {
        session: u64,
        path: PathBuf,
        adapter: u64,
        pid: u32,
        max_width: u32,
        max_height: u32,
    },
    Play,
    Pause,
    /// Goes to this many seconds from the start.
    Seek {
        seconds: f64,
    },
    /// 0 (silent) to 1 (full).
    Volume {
        level: f64,
    },
    Mute {
        muted: bool,
    },
    /// Stops and closes the video.
    Close,
}

/// Whether a video plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlayState {
    Playing,
    Paused,
    Ended,
}

/// What the host tells Arke, about the session its `open` named.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "report", rename_all = "snake_case")]
pub(crate) enum Report {
    /// Ready: the frames' size, the length in seconds (`None`: unknown), whether there's sound,
    /// and the ring's texture handles (valid in Arke's process).
    Opened {
        session: u64,
        width: u32,
        height: u32,
        duration: Option<f64>,
        has_audio: bool,
        handles: Vec<u64>,
    },
    /// The ring's texture `index` holds the newest frame, at `position` seconds.
    Frame {
        session: u64,
        index: usize,
        position: f64,
    },
    State {
        session: u64,
        state: PlayState,
    },
    /// The video can't be played (here, or any further): why, for the log.
    Error {
        session: u64,
        text: String,
    },
    /// Closed, as asked.
    Closed {
        session: u64,
    },
}

impl Report {
    /// The session the report is about.
    pub(crate) const fn session(&self) -> u64 {
        match self {
            Self::Opened { session, .. }
            | Self::Frame { session, .. }
            | Self::State { session, .. }
            | Self::Error { session, .. }
            | Self::Closed { session } => *session,
        }
    }
}

/// One message as its line (without the line break).
pub(crate) fn encode<T: Serialize>(message: &T) -> Option<String> {
    serde_json::to_string(message).ok()
}

/// A line read from the other side; `None` for anything else (in tests, the harness's output).
pub(crate) fn decode<T: for<'de> Deserialize<'de>>(line: &str) -> Option<T> {
    serde_json::from_str(line.trim()).ok()
}

// ───────────────────────── Host side ─────────────────────────

/// Entry point of `arke.exe --video-host`: plays what Arke asks until Arke closes its input, or
/// for [`IDLE`] nothing is open.
pub(crate) fn run() {
    crate::platform::sys::precise_video_timer();
    let (tx, rx) = flume::unbounded::<Command>();
    crate::platform::spawn_thread("video-host-in", move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if let Some(command) = decode(&line)
                && tx.send(command).is_err()
            {
                break;
            }
        }
    });
    let mut out = std::io::stdout().lock();
    let mut send = |report: &Report| {
        encode(report)
            .is_some_and(|line| writeln!(out, "{line}").and_then(|()| out.flush()).is_ok())
    };
    let mut open: Option<(u64, VideoPlayer)> = None;
    let mut busy_until = Instant::now();
    loop {
        let wait = match &open {
            Some((_, player)) if player.playing() || Instant::now() < busy_until => TICK,
            Some(_) => PAUSED_TICK,
            None => IDLE,
        };
        match rx.recv_timeout(wait) {
            Ok(command) => {
                busy_until = Instant::now() + BUSY;
                if !serve(command, &mut open, &mut send) {
                    break;
                }
            }
            // Idle long enough with nothing open, or Arke is gone.
            Err(flume::RecvTimeoutError::Timeout) => {
                if open.is_none() {
                    break;
                }
            }
            Err(flume::RecvTimeoutError::Disconnected) => break,
        }
        let Some((session, player)) = open.as_mut() else {
            continue;
        };
        let session = *session;
        let mut ok = true;
        for event in player.events() {
            let report = match event {
                VideoEvent::Playing => Report::State {
                    session,
                    state: PlayState::Playing,
                },
                VideoEvent::Paused => Report::State {
                    session,
                    state: PlayState::Paused,
                },
                VideoEvent::Ended => Report::State {
                    session,
                    state: PlayState::Ended,
                },
                VideoEvent::Error(text) => Report::Error { session, text },
            };
            ok &= send(&report);
        }
        if let Some((index, position)) = player.tick() {
            ok &= send(&Report::Frame {
                session,
                index,
                position,
            });
        }
        if !ok {
            // Arke is gone.
            break;
        }
    }
}

/// Carries out one command; false when Arke can't be told anything any more.
fn serve(
    command: Command,
    open: &mut Option<(u64, VideoPlayer)>,
    send: &mut impl FnMut(&Report) -> bool,
) -> bool {
    match command {
        Command::Open {
            session,
            path,
            adapter,
            pid,
            max_width,
            max_height,
        } => {
            // Whatever played stops first: one video at a time.
            *open = None;
            let request = VideoOpenRequest {
                path: &path,
                adapter_luid: adapter,
                arke_pid: pid,
                max_width,
                max_height,
            };
            match VideoPlayer::open(&request) {
                Ok((player, opened)) => {
                    *open = Some((session, player));
                    send(&Report::Opened {
                        session,
                        width: opened.width,
                        height: opened.height,
                        duration: opened.duration,
                        has_audio: opened.has_audio,
                        handles: opened.handles,
                    })
                }
                Err(err) => {
                    log::info!("video host: {}: {err}", path.display());
                    send(&Report::Error {
                        session,
                        text: err.to_string(),
                    })
                }
            }
        }
        Command::Close => match open.take() {
            Some((session, player)) => {
                drop(player);
                send(&Report::Closed { session })
            }
            None => true,
        },
        command => {
            if let Some((_, player)) = open.as_ref() {
                match command {
                    Command::Play => player.play(),
                    Command::Pause => player.pause(),
                    Command::Seek { seconds } => player.seek(seconds),
                    Command::Volume { level } => player.set_volume(level),
                    Command::Mute { muted } => player.set_muted(muted),
                    Command::Open { .. } | Command::Close => {}
                }
            }
            true
        }
    }
}

// ───────────────────────── Arke side ─────────────────────────

/// A video opened in a host, as Quick Look holds it: commands go in, reports come out (only this
/// session's). Dropping it closes the video in the host and closes the texture handles it was
/// given.
pub(crate) struct VideoSession {
    pub(crate) id: u64,
    commands: flume::Sender<Command>,
    pub(crate) reports: flume::Receiver<Report>,
    /// Closes a texture handle the host gave (a no-op for a fake host).
    release: fn(u64),
    /// The handles of the `opened` taken in with [`VideoSession::take_handles`].
    handles: Mutex<Vec<u64>>,
}

impl VideoSession {
    /// A session whose commands and reports are the given channel ends; `release` closes a
    /// texture handle. The real host's is made by [`open`]; tests make their own.
    pub(crate) fn new(
        id: u64,
        commands: flume::Sender<Command>,
        reports: flume::Receiver<Report>,
        release: fn(u64),
    ) -> Self {
        Self {
            id,
            commands,
            reports,
            release,
            handles: Mutex::default(),
        }
    }

    /// Sends a command (never waits; a host that's gone has nothing to do with it).
    pub(crate) fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Takes the texture handles of an `opened` into the session's keeping, to be closed with it.
    pub(crate) fn keep_handles(&self, handles: &[u64]) {
        self.handles.lock().extend_from_slice(handles);
    }
}

impl Drop for VideoSession {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
        for handle in self.handles.get_mut().drain(..) {
            (self.release)(handle);
        }
    }
}

/// The next session's id; 0 is never one.
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// The running host: its process, its input, and the session its reports go to.
struct Host {
    child: Child,
    stdin: ChildStdin,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Where the reader thread sends reports: the session being played, its channel, and whether its
/// open was answered.
struct Route {
    session: u64,
    reports: flume::Sender<Report>,
    answered: Arc<std::sync::atomic::AtomicBool>,
}

struct State {
    host: Option<Host>,
    /// Bumped for each host started, so a reader thread knows whether its host is still the one.
    host_generation: u64,
    route: Option<Route>,
    /// Until when not to try starting a host again.
    blocked_until: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State {
    host: None,
    host_generation: 0,
    route: None,
    blocked_until: None,
});

/// Opens `path` in the video host, started if need be, all on a thread of its own: the caller
/// gets the session at once and hears from it through its reports. `adapter` is the LUID of the
/// adapter Arke renders with (0: unknown, and the video falls back); `max` the largest frame
/// worth making, in device pixels.
pub(crate) fn open(path: &Path, adapter: u64, max: (u32, u32)) -> VideoSession {
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let (commands, from_session) = flume::unbounded();
    let (to_session, reports) = flume::unbounded();
    let open = Command::Open {
        session: id,
        path: path.to_path_buf(),
        adapter,
        pid: std::process::id(),
        max_width: max.0,
        max_height: max.1,
    };
    crate::platform::spawn_thread("video-session", move || {
        drive(id, open, &from_session, &to_session);
    });
    VideoSession::new(
        id,
        commands,
        reports,
        crate::platform::sys::close_shared_handle,
    )
}

/// A session's thread: sends its open, then its commands, until it closes (or is dropped).
fn drive(
    id: u64,
    open: Command,
    commands: &flume::Receiver<Command>,
    reports: &flume::Sender<Report>,
) {
    let fail = |text: &str| {
        let _ = reports.send(Report::Error {
            session: id,
            text: text.to_owned(),
        });
    };
    let answered = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let route = Route {
        session: id,
        reports: reports.clone(),
        answered: Arc::clone(&answered),
    };
    if let Err(err) = send_open(&open, route) {
        log::warn!("video host: {err}");
        fail(&err);
        return;
    }
    let started = Instant::now();
    loop {
        // A host that doesn't answer the open is stuck in a decoder: end it.
        let wait = if answered.load(Ordering::Relaxed) {
            Duration::from_secs(3600)
        } else {
            OPEN_TIMEOUT.saturating_sub(started.elapsed())
        };
        match commands.recv_timeout(wait) {
            Ok(Command::Close) | Err(flume::RecvTimeoutError::Disconnected) => {
                close(id);
                return;
            }
            Ok(command) => {
                if !write_to_host(id, &command) {
                    fail("the video host ended");
                    return;
                }
            }
            Err(flume::RecvTimeoutError::Timeout) => {
                if !answered.load(Ordering::Relaxed) {
                    log::warn!("video host: no answer to an open, ending it");
                    end_host_of(id);
                    fail("the video host didn't answer");
                    return;
                }
            }
        }
    }
}

/// Starts a host if none runs, makes `route` the session reports go to, and sends the open; a
/// host that exited meanwhile (its idle exit) is started again once.
#[expect(
    clippy::significant_drop_tightening,
    reason = "held across starting the host, so two opens never start two hosts; a session thread"
)]
fn send_open(open: &Command, route: Route) -> Result<(), String> {
    let line = encode(open).ok_or("can't encode the open")?;
    let mut state = STATE.lock();
    if let Some(old) = state.route.take() {
        // One video at a time: the one playing before is over.
        let _ = old.reports.send(Report::Error {
            session: old.session,
            text: "another video opened".into(),
        });
    }
    state.route = Some(route);
    for _ in 0..2 {
        if state.host.is_none() {
            if state.blocked_until.is_some_and(|t| Instant::now() < t) {
                state.route = None;
                return Err("the video host can't start (tried recently)".into());
            }
            state.host_generation += 1;
            match spawn(state.host_generation) {
                Ok(host) => {
                    state.blocked_until = None;
                    state.host = Some(host);
                }
                Err(err) => {
                    state.blocked_until = Some(Instant::now() + SPAWN_COOLDOWN);
                    state.route = None;
                    return Err(format!("the video host can't start: {err}"));
                }
            }
        }
        let Some(host) = state.host.as_mut() else {
            continue;
        };
        if writeln!(host.stdin, "{line}")
            .and_then(|()| host.stdin.flush())
            .is_ok()
        {
            return Ok(());
        }
        state.host = None;
    }
    state.route = None;
    Err("the video host doesn't take requests".into())
}

/// Sends a command of session `id`; false when the host is gone. Nothing is sent once another
/// session took over.
fn write_to_host(id: u64, command: &Command) -> bool {
    let Some(line) = encode(command) else {
        return true;
    };
    let mut state = STATE.lock();
    if state.route.as_ref().is_none_or(|r| r.session != id) {
        return true;
    }
    let Some(host) = state.host.as_mut() else {
        return false;
    };
    let ok = writeln!(host.stdin, "{line}")
        .and_then(|()| host.stdin.flush())
        .is_ok();
    if !ok {
        state.host = None;
        state.route = None;
    }
    ok
}

/// Session `id` is done: the host closes its video (unless another session took over).
fn close(id: u64) {
    let mut state = STATE.lock();
    if state.route.as_ref().is_none_or(|r| r.session != id) {
        return;
    }
    state.route = None;
    let failed = match (state.host.as_mut(), encode(&Command::Close)) {
        (Some(host), Some(line)) => writeln!(host.stdin, "{line}")
            .and_then(|()| host.stdin.flush())
            .is_err(),
        _ => false,
    };
    if failed {
        state.host = None;
    }
}

/// Ends the host session `id` is playing in (it is stuck).
fn end_host_of(id: u64) {
    let mut state = STATE.lock();
    if state.route.as_ref().is_some_and(|r| r.session == id) {
        state.route = None;
        state.host = None;
    }
}

/// The command that starts a host: this exe with [`HOST_ARG`].
fn spawn(generation: u64) -> std::io::Result<Host> {
    if std::env::var_os("ARKE_TEST_HOST_BLOCKED").is_some() {
        return Err(std::io::Error::other("blocked (test)"));
    }
    let mut command = Process::new(std::env::current_exe()?);
    command
        .arg(HOST_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // Normal priority, unlike the other helpers: it plays sound and keeps time.
    let mut child = crate::platform::sys::without_console(&mut command).spawn()?;
    crate::platform::sys::end_with_arke(&child);
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(std::io::Error::other("no pipes to the video host"));
    };
    std::thread::Builder::new()
        .name("video-host-read".into())
        .spawn(move || read_reports(generation, stdout))?;
    Ok(Host { child, stdin })
}

/// The host's reports, passed on to the session they're about. Texture handles of an `opened`
/// no session takes are closed here. When the host ends, the session playing hears of it.
fn read_reports(generation: u64, stdout: std::process::ChildStdout) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Some(report) = decode::<Report>(&line) else {
            continue;
        };
        let target = {
            let state = STATE.lock();
            state
                .route
                .as_ref()
                .filter(|r| r.session == report.session() && state.host_generation == generation)
                .map(|r| (r.reports.clone(), Arc::clone(&r.answered)))
        };
        match target {
            Some((reports, answered)) => {
                if matches!(report, Report::Opened { .. } | Report::Error { .. }) {
                    answered.store(true, Ordering::Relaxed);
                }
                // Quick Look moved on meanwhile: nobody takes the textures.
                if let Err(flume::SendError(Report::Opened { handles, .. })) = reports.send(report)
                {
                    for handle in handles {
                        crate::platform::sys::close_shared_handle(handle);
                    }
                }
            }
            None => {
                if let Report::Opened { handles, .. } = report {
                    for handle in handles {
                        crate::platform::sys::close_shared_handle(handle);
                    }
                }
            }
        }
    }
    let mut state = STATE.lock();
    if state.host_generation != generation {
        return;
    }
    state.host = None;
    if let Some(route) = state.route.take() {
        log::info!("video host ended while playing");
        let _ = route.reports.send(Report::Error {
            session: route.session,
            text: "the video host ended".into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every message survives its line: tagged by kind, fields by name.
    #[test]
    fn messages_round_trip() {
        let commands = [
            Command::Open {
                session: 7,
                path: PathBuf::from(r"C:\clips\trip.mp4"),
                adapter: 0x1_0000_00ab,
                pid: 4242,
                max_width: 2560,
                max_height: 1440,
            },
            Command::Play,
            Command::Pause,
            Command::Seek { seconds: 12.5 },
            Command::Volume { level: 0.25 },
            Command::Mute { muted: true },
            Command::Close,
        ];
        for command in commands {
            let line = encode(&command).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(decode::<Command>(&line), Some(command));
        }
        let reports = [
            Report::Opened {
                session: 7,
                width: 1920,
                height: 1080,
                duration: Some(61.5),
                has_audio: true,
                handles: vec![0x4a8, 0x4ac, 0x4b0],
            },
            Report::Opened {
                session: 8,
                width: 640,
                height: 360,
                duration: None,
                has_audio: false,
                handles: vec![],
            },
            Report::Frame {
                session: 7,
                index: 2,
                position: 3.25,
            },
            Report::State {
                session: 7,
                state: PlayState::Ended,
            },
            Report::Error {
                session: 7,
                text: "can't play the file: no codec".into(),
            },
            Report::Closed { session: 7 },
        ];
        for report in reports {
            let line = encode(&report).unwrap();
            assert_eq!(decode::<Report>(&line), Some(report));
        }
    }

    /// The wire format is what the module documents (the host and Arke may be different builds
    /// only in tests, but a log line should read as documented).
    #[test]
    fn lines_are_tagged_by_kind() {
        assert_eq!(encode(&Command::Play).unwrap(), r#"{"cmd":"play"}"#);
        assert_eq!(
            encode(&Command::Seek { seconds: 5.0 }).unwrap(),
            r#"{"cmd":"seek","seconds":5.0}"#
        );
        assert_eq!(
            encode(&Report::State {
                session: 3,
                state: PlayState::Playing
            })
            .unwrap(),
            r#"{"report":"state","session":3,"state":"playing"}"#
        );
        assert_eq!(
            decode::<Report>(r#"{"report":"frame","session":3,"index":1,"position":0.5}"#),
            Some(Report::Frame {
                session: 3,
                index: 1,
                position: 0.5
            })
        );
    }

    /// Lines that aren't messages (the test harness's own output, a truncated line) are skipped.
    #[test]
    fn other_lines_are_skipped() {
        assert_eq!(decode::<Report>("running 1 test"), None);
        assert_eq!(decode::<Report>(r#"{"report":"frame","session":3"#), None);
        assert_eq!(decode::<Command>(r#"{"cmd":"rewind"}"#), None);
        assert_eq!(decode::<Report>(""), None);
    }

    /// Each report names its session.
    #[test]
    fn reports_name_their_session() {
        assert_eq!(Report::Closed { session: 9 }.session(), 9);
        assert_eq!(
            Report::Error {
                session: 4,
                text: String::new()
            }
            .session(),
            4
        );
    }

    /// Dropping a session closes the video and the handles it kept, once.
    #[test]
    fn dropping_a_session_closes_it() {
        static CLOSED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
        let (commands, from_session) = flume::unbounded();
        let (_to_session, reports) = flume::unbounded();
        let session = VideoSession::new(1, commands, reports, |h| CLOSED.lock().push(h));
        session.keep_handles(&[11, 12, 13]);
        session.send(Command::Play);
        drop(session);
        assert_eq!(
            from_session.try_iter().collect::<Vec<_>>(),
            [Command::Play, Command::Close]
        );
        assert_eq!(*CLOSED.lock(), [11, 12, 13]);
    }
}
