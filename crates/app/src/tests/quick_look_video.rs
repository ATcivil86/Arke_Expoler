//! GPUI tests for videos playing in Quick Look (#37), with a fake video host (`FakeVideoHost`):
//! no process, no decoding, no graphics device.

use gpui::px;

use super::*;
use crate::explorer::{PreviewBody, VideoShown};
use crate::video_host::Command;

/// A folder of videos (and a text file, which Quick Look doesn't play), Quick Look open on the
/// first item.
fn look_at_videos<'a>(
    cx: &'a mut TestAppContext,
    names: &[&str],
) -> (Entity<Explorer>, Arc<FakeShell>, &'a mut VisualTestContext) {
    let fs = FakeFs::new();
    let mut entries: Vec<Entry> = names.iter().map(|n| file(n, 4_000_000)).collect();
    entries.push(file("zz-notes.txt", 12));
    fs.insert_dir(r"C:\clips", entries);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, Arc::clone(&shell), r"C:\clips");
    wait_until(cx, &view, "load", loaded(r"C:\clips"));
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    cx.simulate_keystrokes("down space");
    assert!(view.update(cx, |v, _| v.quick_look.open));
    (view, shell, cx)
}

fn shown(view: &Entity<Explorer>, cx: &mut VisualTestContext) -> Option<VideoShown> {
    view.update(cx, |v, _| v.video_shown_for_test())
}

/// The commands the fake host got for session `id`.
fn commands_of(shell: &FakeShell, id: u64) -> Vec<Command> {
    shell
        .videos
        .commands()
        .into_iter()
        .filter(|(session, _)| *session == id)
        .map(|(_, command)| command)
        .collect()
}

/// Waits until the fake host got `command` for session `id` `times` times, and the answer it
/// sent first is taken in.
fn wait_for_command(
    cx: &mut VisualTestContext,
    view: &Entity<Explorer>,
    shell: &FakeShell,
    (id, command, times): (u64, &Command, usize),
) {
    wait_until(
        cx,
        view,
        &format!("{command:?} sent to session {id}"),
        |_| {
            commands_of(shell, id)
                .iter()
                .filter(|c| *c == command)
                .count()
                >= times
        },
    );
    cx.run_until_parked();
}

/// Quick Look on a video playing, its start answered by the host.
fn playing(cx: &mut VisualTestContext, view: &Entity<Explorer>, shell: &FakeShell, id: u64) {
    wait_for_command(cx, view, shell, (id, &Command::Play, 1));
    wait_until(cx, view, "the video plays", |v| {
        v.video_shown_for_test() == Some(VideoShown::Playing)
    });
}

/// Quick Look on a video plays it at once, with sound: the player replaces the poster frame, the
/// control bar is drawn, and nothing warns.
#[gpui::test]
fn opening_a_video_shows_the_player(cx: &mut TestAppContext) {
    let (view, shell, cx) = look_at_videos(cx, &["trip.mp4"]);
    playing(cx, &view, &shell, 1);
    cx.run_until_parked();
    assert!(cx.debug_bounds("ql-video").is_some(), "the player is drawn");
    assert!(cx.debug_bounds("ql-video-controls").is_some());
    assert!(cx.debug_bounds("ql-video-play").is_some());
    assert!(cx.debug_bounds("ql-video-mute").is_some(), "it has sound");
    assert!(cx.debug_bounds("ql-video-note").is_none());
    let first = commands_of(&shell, 1);
    assert_eq!(first.first(), Some(&Command::Play), "it starts playing");
    assert!(
        !first.contains(&Command::Mute { muted: true }),
        "with sound"
    );
}

/// K pauses and plays again (Space still closes Quick Look); Right and Left seek by 5 seconds and
/// stay on the item; the play button does what K does.
#[gpui::test]
fn player_keys_send_commands(cx: &mut TestAppContext) {
    let (view, shell, cx) = look_at_videos(cx, &["trip.mp4", "walk.mp4"]);
    playing(cx, &view, &shell, 1);

    cx.simulate_keystrokes("k");
    wait_for_command(cx, &view, &shell, (1, &Command::Pause, 1));
    assert_eq!(shown(&view, cx), Some(VideoShown::Paused));
    cx.simulate_keystrokes("k");
    wait_for_command(cx, &view, &shell, (1, &Command::Play, 2));
    assert_eq!(shown(&view, cx), Some(VideoShown::Playing));

    cx.simulate_keystrokes("right");
    wait_for_command(cx, &view, &shell, (1, &Command::Seek { seconds: 5. }, 1));
    assert_eq!(
        view.update(cx, |v, _| v.video_position_for_test()),
        Some(5.)
    );
    cx.simulate_keystrokes("right right");
    wait_for_command(cx, &view, &shell, (1, &Command::Seek { seconds: 15. }, 1));
    cx.simulate_keystrokes("left");
    wait_for_command(cx, &view, &shell, (1, &Command::Seek { seconds: 10. }, 1));
    assert_eq!(
        view.update(cx, |v, _| v.video_position_for_test()),
        Some(10.)
    );
    // The arrows seek; they don't move through the list.
    assert!(view.update(cx, |v, _| v.quick_look.open));
    assert_eq!(
        view.update(cx, |v, _| v.preview.as_ref().map(|p| p.path.clone())),
        Some(PathBuf::from(r"C:\clips\trip.mp4"))
    );

    // The play button pauses, like K.
    cx.run_until_parked();
    let button = cx
        .debug_bounds("ql-video-play")
        .expect("the play button is drawn");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    wait_for_command(cx, &view, &shell, (1, &Command::Pause, 2));
    assert_eq!(shown(&view, cx), Some(VideoShown::Paused));

    // Space closes Quick Look, and with it the video.
    cx.simulate_keystrokes("space");
    assert!(!view.update(cx, |v, _| v.quick_look.open));
    cx.run_until_parked();
    assert_eq!(shown(&view, cx), None);
    wait_for_command(cx, &view, &shell, (1, &Command::Close, 1));
}

/// A video the host can't play falls back to its poster frame with a note and Open; K is no
/// player's then. One with no player at all shows the poster frame as before, with no note.
#[gpui::test]
fn a_host_error_falls_back_to_the_poster(cx: &mut TestAppContext) {
    let (view, _shell, cx) = look_at_videos(cx, &["nocodec.mp4", "noplayer.mp4"]);
    wait_until(cx, &view, "the video failed", |v| {
        v.video_shown_for_test() == Some(VideoShown::Failed)
    });
    wait_until(cx, &view, "the poster frame", |v| {
        v.preview
            .as_ref()
            .is_some_and(|p| matches!(p.body, PreviewBody::Image { .. }))
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ql-video").is_none(), "no player");
    assert!(cx.debug_bounds("ql-video-note").is_some(), "the note");
    assert!(cx.debug_bounds("ql-video-open").is_some(), "and Open");
    cx.simulate_keystrokes("k");
    assert_eq!(shown(&view, cx), Some(VideoShown::Failed));

    cx.simulate_keystrokes("down");
    wait_until(cx, &view, "the next video", |v| {
        v.video_shown_for_test() == Some(VideoShown::Unavailable)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ql-video-note").is_none(), "no note");
    assert!(cx.debug_bounds("ql-video").is_none());
}

/// Moving to another item closes the video in the host and plays the next one; an item that
/// isn't a video plays nothing.
#[gpui::test]
fn switching_items_closes_the_video(cx: &mut TestAppContext) {
    let (view, shell, cx) = look_at_videos(cx, &["a.mp4", "b.mkv"]);
    playing(cx, &view, &shell, 1);

    cx.simulate_keystrokes("down");
    wait_for_command(cx, &view, &shell, (1, &Command::Close, 1));
    playing(cx, &view, &shell, 2);
    assert_eq!(commands_of(&shell, 2).first(), Some(&Command::Play));
    assert_eq!(
        view.update(cx, |v, _| v.preview.as_ref().map(|p| p.path.clone())),
        Some(PathBuf::from(r"C:\clips\b.mkv"))
    );

    cx.simulate_keystrokes("down");
    wait_for_command(cx, &view, &shell, (2, &Command::Close, 1));
    assert_eq!(shown(&view, cx), None, "a text file plays nothing");
    assert!(commands_of(&shell, 3).is_empty(), "no third session");
}
