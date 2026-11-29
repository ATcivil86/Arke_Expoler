//! GPUI tests: "Continue as administrator" after an operation was refused for lack of permission
//! (#586). The fake shell stands in for the system's permission prompt and the copy engine run
//! as administrator; the platform layer's own part is tested in `windows/fileops.rs`.

use super::*;
use crate::explorer::ErrorAction;
use crate::op_center::{JobState, OpCenter};
use crate::shell::{ElevatedOp, Landing};

fn elevated(shell: &FakeShell) -> Vec<ElevatedOp> {
    shell.elevated.lock().clone()
}

/// A recycle in a folder only administrators may change: the item refused is offered to run
/// again as administrator, on the toast and in the operation center, with the failure saying
/// that administrator permission is needed. Running it shows its progress in the operation
/// center as the engine reports it, Cancel there stops it, and nothing is offered to undo.
#[gpui::test]
fn access_denied_offers_to_continue_as_administrator(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let dir_path = Path::new(r"C:\pf");
    fs.insert_dir(dir_path, vec![file("free.txt", 1), file("locked.dll", 1)]);
    let shell = Arc::new(FakeShell::default());
    apply_to_fake_fs(&fs, &shell);
    shell.elevation.store(true, Ordering::Relaxed);
    let locked = PathBuf::from(r"C:\pf\locked.dll");
    shell
        .fail_delete
        .lock()
        .push((locked.clone(), FailReason::AccessDenied, Vec::new()));
    let (view, cx) = setup(cx, Arc::clone(&fs), Arc::clone(&shell), r"C:\pf");
    wait_until(cx, &view, "load", loaded(r"C:\pf"));
    wait_watcher(&fs, dir_path);

    cx.simulate_keystrokes("ctrl-a delete");
    wait_until(cx, &view, "refused", |v| {
        v.running.count() == 0 && v.error.is_some()
    });
    let again = FileOp::Delete {
        paths: vec![locked],
        recycle: true,
    };
    view.update(cx, |v, _| {
        let error = v.error.clone().unwrap();
        assert!(error.contains(&*t!("elevate.needed")), "{error}");
        assert_eq!(
            v.error_action,
            Some(ErrorAction::Elevate(Box::new(again.clone())))
        );
    });
    let failed = cx.update(|_, cx| {
        let job = OpCenter::jobs(cx).last().unwrap();
        let JobState::Failed(why) = &job.state else {
            panic!("{:?}", job.state);
        };
        (why.contains(&*t!("elevate.needed")), job.elevate.clone())
    });
    assert_eq!(failed, (true, Some(again.clone())));

    // Continue: it runs as administrator (no conflicts to settle for a delete), listed in the
    // operation center while it runs.
    let (release, gate) = flume::unbounded();
    *shell.elevate_gate.lock() = Some(gate);
    cx.update(|window, cx| view.update(cx, |v, cx| v.run_error_action(window, cx)));
    wait_until(cx, &view, "running as administrator", |_| {
        !elevated(&shell).is_empty()
    });
    assert_eq!(elevated(&shell), [ElevatedOp::plain(again.clone())]);
    let progress = cx.update(|_, cx| {
        let job = OpCenter::jobs(cx).last().unwrap();
        assert!(job.running(), "{:?}", job.state);
        assert_eq!(job.verb, "op.recycle");
        (job.fraction(), job.done_items(), Arc::clone(&job.progress))
    });
    assert_eq!((progress.0, progress.1), (Some(0.25), 1));
    view.update(cx, |v, _| assert_eq!(v.running.count(), 1));

    // Cancel in the operation center: the engine stops before its next item.
    progress.2.cancel.store(true, Ordering::Relaxed);
    wait_until(cx, &view, "cancelled", |v| v.running.count() == 0);
    let finished = cx.update(|_, cx| {
        let job = OpCenter::jobs(cx).last().unwrap();
        (job.state.clone(), job.undo, job.elevate.is_some())
    });
    assert_eq!(
        finished,
        (JobState::Cancelled, None, false),
        "cancelled, nothing to undo"
    );
    view.update(cx, |v, _| {
        assert_eq!(
            v.notice.text.as_deref(),
            Some(&*t!("ops.cancelled", op = t!("op.recycle")))
        );
        assert_eq!(v.error, None);
    });

    // Run to the end, it is done, and there is still nothing to undo.
    *shell.elevate_gate.lock() = None;
    drop(release);
    view.update(cx, |v, cx| v.continue_elevated(again.clone(), cx));
    wait_until(cx, &view, "done", |v| {
        v.running.count() == 0 && elevated(&shell).len() == 2
    });
    let done = cx.update(|_, cx| {
        let job = OpCenter::jobs(cx).last().unwrap();
        (matches!(job.state, JobState::Done { .. }), job.undo)
    });
    assert_eq!(done, (true, None));
}

/// Failures permission doesn't fix (an item in use, gone, a path too long) offer only what they
/// offered before, and so does "access denied" where asking for permission can't help (Arke runs
/// as administrator already, or the place is on the network).
#[gpui::test]
fn other_failures_offer_no_administrator(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let dir_path = Path::new(r"C:\pf");
    fs.insert_dir(dir_path, vec![file("busy.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    apply_to_fake_fs(&fs, &shell);
    shell.elevation.store(true, Ordering::Relaxed);
    let busy = PathBuf::from(r"C:\pf\busy.txt");
    let (view, cx) = setup(cx, Arc::clone(&fs), Arc::clone(&shell), r"C:\pf");
    wait_until(cx, &view, "load", loaded(r"C:\pf"));
    let retry = FileOp::Delete {
        paths: vec![busy.clone()],
        recycle: true,
    };
    // Why it failed, whether asking for permission could help, and whether Retry is offered.
    let cases = [
        (FailReason::InUse, true, true),
        (FailReason::Gone, true, false),
        (FailReason::PathTooLong, true, false),
        // Asking for permission can't help here (already administrator, or on the network).
        (FailReason::AccessDenied, false, true),
    ];
    for (reason, can_elevate, retried) in cases {
        shell.elevation.store(can_elevate, Ordering::Relaxed);
        *shell.fail_delete.lock() = vec![(busy.clone(), reason, Vec::new())];
        view.update(cx, |v, _| {
            v.error = None;
            v.error_action = None;
        });
        cx.simulate_keystrokes("ctrl-a delete");
        wait_until(cx, &view, "failed", |v| {
            v.running.count() == 0 && v.error.is_some()
        });
        view.update(cx, |v, _| {
            let error = v.error.clone().unwrap();
            assert!(
                !error.contains(&*t!("elevate.needed")),
                "{reason:?}: {error}"
            );
            let expected = retried.then(|| ErrorAction::RetryOp(Box::new(retry.clone())));
            assert_eq!(v.error_action, expected, "{reason:?}");
        });
        let elevate = cx.update(|_, cx| OpCenter::jobs(cx).last().unwrap().elevate.clone());
        assert_eq!(elevate, None, "{reason:?}");
    }
    assert!(elevated(&shell).is_empty());
}

/// Before a copy runs as administrator, where the engine would replace anything with an item's
/// name without asking, the names taken in the destination are asked about: nothing runs until
/// the user answers, Cancel runs nothing, and each answer reaches the engine for every item in
/// conflict (Keep both under a free name, Replace, Skip), while the free item goes as it is.
#[gpui::test]
fn name_conflicts_are_settled_before_running_as_administrator(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\src", vec![file("a.txt", 1), file("b.txt", 1)]);
    fs.insert_dir(r"C:\pf", vec![file("A.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    shell.elevation.store(true, Ordering::Relaxed);
    let (view, cx) = setup(cx, Arc::clone(&fs), Arc::clone(&shell), r"C:\src");
    wait_until(cx, &view, "load", loaded(r"C:\src"));
    let (a, b) = (
        PathBuf::from(r"C:\src\a.txt"),
        PathBuf::from(r"C:\src\b.txt"),
    );
    let op = FileOp::Copy {
        sources: vec![a.clone(), b.clone()],
        dest: PathBuf::from(r"C:\pf"),
    };
    let ask = |cx: &mut VisualTestContext| {
        view.update(cx, |v, cx| v.continue_elevated(op.clone(), cx));
        wait_until(cx, &view, "asks about the names", |v| {
            v.confirm_title().is_some()
        });
        view.update(cx, |v, _| {
            assert_eq!(
                v.confirm_title().as_deref(),
                Some(&*t!("elevate.conflict_title"))
            );
            assert_eq!(
                v.confirm_body().as_deref(),
                Some(&*t!("elevate.conflict_one", name = "a.txt", dest = "pf"))
            );
        });
        assert!(
            elevated(&shell).is_empty(),
            "nothing runs before the answer"
        );
    };

    ask(cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(elevated(&shell).is_empty(), "Cancel runs nothing");

    let settled = |cx: &mut VisualTestContext, count: usize| {
        wait_until(cx, &view, "runs as administrator", |v| {
            v.running.count() == 0 && elevated(&shell).len() == count
        });
        elevated(&shell).pop().unwrap()
    };
    // Enter: Keep both.
    ask(cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        settled(cx, 1),
        ElevatedOp {
            op: op.clone(),
            landings: vec![Landing::Renamed("a (2).txt".into()), Landing::Free],
        }
    );
    // Replace.
    ask(cx);
    let replace = cx
        .debug_bounds("confirm-answer-2")
        .expect("Replace is drawn");
    cx.simulate_click(replace.center(), gpui::Modifiers::none());
    assert_eq!(
        settled(cx, 2),
        ElevatedOp {
            op: op.clone(),
            landings: vec![Landing::Replaces, Landing::Free],
        }
    );
    // Skip: only the free item goes.
    ask(cx);
    let skip = cx.debug_bounds("confirm-answer-1").expect("Skip is drawn");
    cx.simulate_click(skip.center(), gpui::Modifiers::none());
    assert_eq!(
        settled(cx, 3),
        ElevatedOp {
            op: FileOp::Copy {
                sources: vec![b],
                dest: PathBuf::from(r"C:\pf"),
            },
            landings: vec![Landing::Free],
        }
    );
}
