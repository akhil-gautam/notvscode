//! The notification model, the toast queue and the spam counter (P7B-T10).
use nv_workspace::notifications::{
    Action, Actions, Change, IntervalCounter, NotificationId, NotificationModel, NotificationSpec,
    Priority, Progress, SPAM_INTERVAL, Segment, Severity, Source, ToastEnv, ToastQueue,
    purge_timeout,
};
use std::time::{Duration, Instant};

fn spec(message: &str) -> NotificationSpec {
    NotificationSpec {
        message: message.to_string(),
        ..NotificationSpec::default()
    }
}

fn with_severity(message: &str, severity: Severity) -> NotificationSpec {
    NotificationSpec {
        severity: Some(severity),
        ..spec(message)
    }
}

fn action(id: &str, label: &str) -> Action {
    Action {
        id: id.to_string(),
        label: label.to_string(),
        command: None,
        run: None,
    }
}

fn with_actions(message: &str, severity: Severity) -> NotificationSpec {
    NotificationSpec {
        severity: Some(severity),
        actions: Actions {
            primary: vec![action("a", "Do it")],
            secondary: vec![],
        },
        ..spec(message)
    }
}

fn env() -> ToastEnv {
    ToastEnv {
        center_visible: false,
        window_focused: true,
        focus_in_notification_quarter: false,
    }
}

fn add(
    model: &mut NotificationModel,
    queue: &mut ToastQueue,
    spec: NotificationSpec,
    now: Instant,
) -> (NotificationId, bool) {
    let id = model.notify(spec).expect("a notification");
    let shown = queue.on_added(model.get(id).unwrap(), &env(), now);
    (id, shown)
}

#[test]
fn an_empty_or_blank_message_makes_no_notification() {
    let mut m = NotificationModel::default();
    assert_eq!(m.notify(spec("")), None);
    assert_eq!(m.notify(spec("   \n ")), None);
    assert!(m.items().is_empty());
}

#[test]
fn newlines_become_spaces_and_the_text_is_trimmed() {
    let mut m = NotificationModel::default();
    let id = m.notify(spec("a\r\nb\nc\n")).unwrap();
    let n = m.get(id).unwrap();
    assert_eq!(n.text(), "a b c");
    assert_eq!(n.raw_message(), "a\r\nb\nc\n");
}

#[test]
fn a_message_over_a_thousand_characters_is_cut_with_an_ellipsis() {
    let mut m = NotificationModel::default();
    let id = m.notify(spec(&"x".repeat(1500))).unwrap();
    assert_eq!(
        m.get(id).unwrap().text(),
        format!("{}...", "x".repeat(1000))
    );
    let exact = m.notify(spec(&"y".repeat(1000))).unwrap();
    assert_eq!(m.get(exact).unwrap().text(), "y".repeat(1000));
}

#[test]
fn severity_defaults_to_info() {
    let mut m = NotificationModel::default();
    let id = m.notify(spec("hello")).unwrap();
    assert_eq!(m.get(id).unwrap().severity(), Severity::Info);
    assert_eq!(m.get(id).unwrap().priority(), Priority::Default);
}

#[test]
fn the_newest_notification_is_first() {
    let mut m = NotificationModel::default();
    let a = m.notify(spec("a")).unwrap();
    let b = m.notify(spec("b")).unwrap();
    let ids: Vec<_> = m.items().iter().map(|n| n.id()).collect();
    assert_eq!(ids, [b, a]);
}

#[test]
fn an_equal_notification_replaces_the_old_one() {
    let mut m = NotificationModel::default();
    let a = m.notify(spec("same")).unwrap();
    let b = m.notify(spec("same")).unwrap();
    assert_eq!(m.items().len(), 1);
    assert_eq!(m.items()[0].id(), b);
    assert_eq!(
        m.drain_changes(),
        [Change::Added(a), Change::Removed(a), Change::Added(b)]
    );
}

#[test]
fn notifications_with_progress_are_never_equal() {
    let mut m = NotificationModel::default();
    let progress = |msg| NotificationSpec {
        progress: Some(Progress::Infinite),
        ..spec(msg)
    };
    m.notify(progress("same")).unwrap();
    m.notify(progress("same")).unwrap();
    assert_eq!(m.items().len(), 2);
    m.notify(spec("same")).unwrap();
    assert_eq!(
        m.items().len(),
        3,
        "a plain one does not replace a progress one"
    );
}

#[test]
fn two_keys_make_two_notifications_even_with_the_same_text() {
    let mut m = NotificationModel::default();
    let keyed = |k: &str| NotificationSpec {
        id: Some(k.to_string()),
        ..spec("same")
    };
    m.notify(keyed("one")).unwrap();
    m.notify(keyed("two")).unwrap();
    assert_eq!(m.items().len(), 2);
}

#[test]
fn the_same_key_replaces_whatever_the_text_is() {
    let mut m = NotificationModel::default();
    let keyed = |msg: &str| NotificationSpec {
        id: Some("k".to_string()),
        ..spec(msg)
    };
    m.notify(keyed("first")).unwrap();
    let b = m.notify(keyed("second")).unwrap();
    assert_eq!(m.items().len(), 1);
    assert_eq!(m.items()[0].id(), b);
    assert_eq!(m.items()[0].text(), "second");
    assert!(m.close_key("k"));
    assert!(!m.close_key("k"));
    assert!(m.items().is_empty());
}

#[test]
fn a_notification_with_actions_starts_expanded_and_cannot_collapse() {
    let mut m = NotificationModel::default();
    let id = m.notify(with_actions("act", Severity::Info)).unwrap();
    let n = m.get(id).unwrap();
    assert!(n.expanded());
    assert!(!n.can_collapse());
    m.drain_changes();
    m.collapse(id);
    m.toggle(id);
    assert!(m.get(id).unwrap().expanded());
    assert!(m.drain_changes().is_empty());
}

#[test]
fn a_plain_notification_starts_collapsed_and_toggles() {
    let mut m = NotificationModel::default();
    let id = m.notify(spec("plain")).unwrap();
    assert!(!m.get(id).unwrap().expanded());
    assert!(m.get(id).unwrap().can_collapse());
    m.drain_changes();
    m.toggle(id);
    assert!(m.get(id).unwrap().expanded());
    m.expand(id);
    assert_eq!(
        m.drain_changes(),
        [Change::Expansion(id)],
        "expand twice fires once"
    );
    m.toggle(id);
    assert!(!m.get(id).unwrap().expanded());
}

#[test]
fn an_error_with_actions_is_sticky_and_a_plain_error_is_not() {
    let mut m = NotificationModel::default();
    let with = m.notify(with_actions("e1", Severity::Error)).unwrap();
    let plain = m.notify(with_severity("e2", Severity::Error)).unwrap();
    let warn_with = m.notify(with_actions("w1", Severity::Warning)).unwrap();
    assert!(m.get(with).unwrap().sticky());
    assert!(!m.get(plain).unwrap().sticky());
    assert!(!m.get(warn_with).unwrap().sticky());
    let explicit = m
        .notify(NotificationSpec {
            sticky: true,
            ..spec("s")
        })
        .unwrap();
    assert!(m.get(explicit).unwrap().sticky());
}

#[test]
fn an_expanded_notification_without_actions_is_sticky() {
    let mut m = NotificationModel::default();
    let id = m.notify(spec("x")).unwrap();
    assert!(!m.get(id).unwrap().sticky());
    m.expand(id);
    assert!(m.get(id).unwrap().sticky());
    m.collapse(id);
    assert!(!m.get(id).unwrap().sticky());
}

#[test]
fn active_progress_makes_a_notification_sticky_until_done() {
    let mut m = NotificationModel::default();
    let id = m
        .notify(NotificationSpec {
            progress: Some(Progress::Infinite),
            ..spec("busy")
        })
        .unwrap();
    assert!(m.get(id).unwrap().sticky());
    assert!(m.get(id).unwrap().has_active_progress());
    m.update_progress(
        id,
        Progress::Total {
            total: 10,
            worked: 3,
        },
    );
    assert!(m.get(id).unwrap().sticky());
    m.update_progress(id, Progress::Done);
    assert!(!m.get(id).unwrap().sticky());
    assert!(!m.get(id).unwrap().has_active_progress());
    assert!(m.get(id).unwrap().has_progress());
}

#[test]
fn clear_all_keeps_notifications_with_active_progress() {
    let mut m = NotificationModel::default();
    m.notify(spec("a")).unwrap();
    m.notify(spec("b")).unwrap();
    let busy = m
        .notify(NotificationSpec {
            progress: Some(Progress::Infinite),
            ..spec("busy")
        })
        .unwrap();
    m.clear_all();
    assert_eq!(m.items().len(), 1);
    assert_eq!(m.items()[0].id(), busy);
}

#[test]
fn do_not_disturb_turns_default_and_optional_into_silent_but_never_errors() {
    let mut m = NotificationModel::default();
    m.set_do_not_disturb(true);
    assert!(m.do_not_disturb());
    let prio = |m: &mut NotificationModel, s: Severity, p: Option<Priority>| {
        let id = m
            .notify(NotificationSpec {
                priority: p,
                ..with_severity(&format!("{s:?}{p:?}"), s)
            })
            .unwrap();
        m.get(id).unwrap().priority()
    };
    assert_eq!(prio(&mut m, Severity::Info, None), Priority::Silent);
    assert_eq!(prio(&mut m, Severity::Warning, None), Priority::Silent);
    assert_eq!(
        prio(&mut m, Severity::Info, Some(Priority::Optional)),
        Priority::Silent
    );
    assert_eq!(prio(&mut m, Severity::Error, None), Priority::Default);
    assert_eq!(
        prio(&mut m, Severity::Info, Some(Priority::Urgent)),
        Priority::Urgent
    );
    m.set_do_not_disturb(false);
    assert_eq!(
        prio(&mut m, Severity::Info, Some(Priority::Default)),
        Priority::Default
    );
}

#[test]
fn a_silenced_source_silences_only_that_source() {
    let mut m = NotificationModel::default();
    let src = |id: &str, label: &str| Source {
        id: id.to_string(),
        label: label.to_string(),
    };
    m.set_source_silenced("lsp", true);
    let a = m
        .notify(NotificationSpec {
            source: Some(src("lsp", "Language Server")),
            ..spec("from lsp")
        })
        .unwrap();
    let b = m
        .notify(NotificationSpec {
            source: Some(src("git", "Git")),
            ..spec("from git")
        })
        .unwrap();
    let c = m.notify(spec("no source")).unwrap();
    let e = m
        .notify(NotificationSpec {
            source: Some(src("lsp", "Language Server")),
            ..with_severity("err from lsp", Severity::Error)
        })
        .unwrap();
    assert_eq!(m.get(a).unwrap().priority(), Priority::Silent);
    assert_eq!(m.get(b).unwrap().priority(), Priority::Default);
    assert_eq!(m.get(c).unwrap().priority(), Priority::Default);
    assert_eq!(m.get(e).unwrap().priority(), Priority::Default);
    let sources = m.sources();
    assert_eq!(
        sources,
        vec![
            (src("git", "Git"), false),
            (src("lsp", "Language Server"), true)
        ]
    );
}

#[test]
fn message_links_split_into_text_and_link_segments() {
    let mut m = NotificationModel::default();
    let id = m
        .notify(spec("See [the docs](https://example.com/x) now"))
        .unwrap();
    assert_eq!(
        m.get(id).unwrap().segments(),
        [
            Segment::Text("See ".into()),
            Segment::Link {
                label: "the docs".into(),
                target: "https://example.com/x".into()
            },
            Segment::Text(" now".into()),
        ]
    );
    let broken = m.notify(spec("[broken](")).unwrap();
    assert_eq!(
        m.get(broken).unwrap().segments(),
        [Segment::Text("[broken](".into())]
    );
    for odd in [
        "[]()",
        "[a](b)[c](d)",
        "[[a](b)",
        "[a]((",
        "](",
        "[",
        "[a](b",
    ] {
        let id = m.notify(spec(odd)).unwrap();
        let joined: String = m
            .get(id)
            .unwrap()
            .segments()
            .iter()
            .map(|s| match s {
                Segment::Text(t) => t.clone(),
                Segment::Link { label, target } => format!("[{label}]({target})"),
            })
            .collect();
        assert_eq!(joined, odd, "segments re-join to the text");
    }
    let two = m.notify(spec("[a](b)[c](d)")).unwrap();
    assert_eq!(m.get(two).unwrap().segments().len(), 2);
    let empty = m.notify(spec("[]()")).unwrap();
    assert_eq!(
        m.get(empty).unwrap().segments(),
        [Segment::Text("[]()".into())]
    );
}

#[test]
fn the_changes_are_drained_in_order() {
    let mut m = NotificationModel::default();
    let a = m.notify(spec("a")).unwrap();
    m.expand(a);
    m.update_message(a, "a2");
    m.update_severity(a, Severity::Warning);
    m.close(a);
    assert_eq!(
        m.drain_changes(),
        [
            Change::Added(a),
            Change::Expansion(a),
            Change::Updated(a),
            Change::Updated(a),
            Change::Removed(a)
        ]
    );
    assert!(m.drain_changes().is_empty());
}

#[test]
fn closing_an_unknown_id_is_false_and_harmless() {
    let mut m = NotificationModel::default();
    assert!(!m.close(NotificationId(99)));
    m.toggle(NotificationId(99));
    assert!(m.drain_changes().is_empty());
}

#[test]
fn updating_a_removed_notification_does_nothing() {
    let mut m = NotificationModel::default();
    let a = m.notify(spec("a")).unwrap();
    m.close(a);
    m.drain_changes();
    m.update_message(a, "b");
    m.update_severity(a, Severity::Error);
    m.update_progress(a, Progress::Infinite);
    assert!(m.drain_changes().is_empty());
    assert!(m.get(a).is_none());
}

// ToastQueue

fn t0() -> Instant {
    Instant::now()
}

#[test]
fn a_default_notification_shows_a_toast() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let (id, shown) = add(&mut m, &mut q, spec("hi"), t0());
    assert!(shown);
    assert_eq!(q.visible(), [id]);
}

#[test]
fn a_silent_notification_shows_no_toast_but_stays_in_the_model() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let (id, shown) = add(
        &mut m,
        &mut q,
        NotificationSpec {
            priority: Some(Priority::Silent),
            ..spec("quiet")
        },
        t0(),
    );
    assert!(!shown);
    assert!(q.visible().is_empty());
    assert!(m.get(id).is_some());
}

#[test]
fn no_toast_while_the_centre_is_visible() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let id = m.notify(spec("hi")).unwrap();
    let env = ToastEnv {
        center_visible: true,
        ..env()
    };
    assert!(!q.on_added(m.get(id).unwrap(), &env, t0()));
    assert!(q.visible().is_empty());
}

#[test]
fn an_optional_notification_is_skipped_when_focus_is_in_the_notification_quarter() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let optional = |msg| NotificationSpec {
        priority: Some(Priority::Optional),
        ..spec(msg)
    };
    let id = m.notify(optional("o1")).unwrap();
    let in_quarter = ToastEnv {
        focus_in_notification_quarter: true,
        ..env()
    };
    assert!(!q.on_added(m.get(id).unwrap(), &in_quarter, t0()));
    let other = m.notify(optional("o2")).unwrap();
    assert!(q.on_added(m.get(other).unwrap(), &env(), t0()));
    let urgent = m
        .notify(NotificationSpec {
            priority: Some(Priority::Urgent),
            ..spec("u")
        })
        .unwrap();
    assert!(q.on_added(m.get(urgent).unwrap(), &in_quarter, t0()));
}

#[test]
fn the_fourth_toast_within_800ms_is_dropped() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let start = t0();
    let mut shown = Vec::new();
    for i in 0..4u64 {
        let (_, s) = add(
            &mut m,
            &mut q,
            spec(&format!("n{i}")),
            start + Duration::from_millis(100 * i),
        );
        shown.push(s);
    }
    assert_eq!(shown, [true, true, true, false]);
    assert_eq!(q.visible().len(), 3);
    assert_eq!(m.items().len(), 4, "the dropped one stays in the center");
    let (fifth, s) = add(
        &mut m,
        &mut q,
        spec("n4"),
        start + Duration::from_millis(900),
    );
    assert!(s, "the counter reset after the interval");
    assert_eq!(q.visible()[0], fifth, "newest first");
}

#[test]
fn interval_counter_resets_only_after_the_interval_has_passed() {
    let mut c = IntervalCounter::new(SPAM_INTERVAL);
    let t = t0();
    assert_eq!(c.increment(t), 1);
    assert_eq!(c.increment(t + Duration::from_millis(800)), 2);
    assert_eq!(c.increment(t + Duration::from_millis(800)), 3);
    assert_eq!(c.increment(t + Duration::from_millis(801)), 1);
}

#[test]
fn an_info_toast_is_purged_after_ten_seconds_a_warning_after_twelve_an_error_after_fifteen() {
    assert_eq!(purge_timeout(Severity::Info), Duration::from_secs(10));
    assert_eq!(purge_timeout(Severity::Warning), Duration::from_secs(12));
    assert_eq!(purge_timeout(Severity::Error), Duration::from_secs(15));
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let t = t0();
    let (i, _) = add(&mut m, &mut q, with_severity("i", Severity::Info), t);
    let (w, _) = add(&mut m, &mut q, with_severity("w", Severity::Warning), t);
    let (e, _) = add(&mut m, &mut q, with_severity("e", Severity::Error), t);
    let at = |s: f64| t + Duration::from_secs_f64(s);
    assert!(q.due(&m, at(9.9), true, &[], &[]).is_empty());
    assert_eq!(q.due(&m, at(10.0), true, &[], &[]), [i]);
    assert!(q.due(&m, at(11.9), true, &[], &[]).is_empty());
    assert_eq!(q.due(&m, at(12.0), true, &[], &[]), [w]);
    assert!(q.due(&m, at(14.9), true, &[], &[]).is_empty());
    assert_eq!(q.due(&m, at(15.0), true, &[], &[]), [e]);
    assert!(q.visible().is_empty());
    assert_eq!(m.items().len(), 3, "purging a toast keeps the notification");
}

#[test]
fn a_sticky_toast_is_never_purged_and_is_re_armed() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let t = t0();
    let (id, _) = add(&mut m, &mut q, with_actions("sticky", Severity::Error), t);
    for k in 1..=3u64 {
        let now = t + Duration::from_secs(15 * k);
        assert!(q.due(&m, now, true, &[], &[]).is_empty());
        assert_eq!(q.next_due_in(&m, now), Some(Duration::from_secs(15)));
    }
    assert_eq!(q.visible(), [id]);
}

#[test]
fn a_hovered_or_keyboard_focused_toast_is_not_purged_and_is_re_armed_for_another_full_timeout() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let t = t0();
    let (a, _) = add(&mut m, &mut q, spec("hover"), t);
    let (b, _) = add(&mut m, &mut q, spec("focus"), t);
    let s = Duration::from_secs;
    assert!(q.due(&m, t + s(10), true, &[a], &[b]).is_empty());
    assert!(q.due(&m, t + s(19), true, &[], &[]).is_empty());
    assert_eq!(q.next_due_in(&m, t + s(19)), Some(s(1)));
    let mut gone = q.due(&m, t + s(20), true, &[], &[]);
    gone.sort();
    assert_eq!(gone, [a, b]);
}

#[test]
fn while_the_window_is_unfocused_nothing_is_purged_and_the_timers_restart_on_focus() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let t = t0();
    let s = Duration::from_secs;
    let (id, _) = add(&mut m, &mut q, spec("away"), t);
    assert!(q.due(&m, t + s(10), false, &[], &[]).is_empty());
    assert!(q.due(&m, t + s(60), false, &[], &[]).is_empty());
    assert_eq!(
        q.next_due_in(&m, t + s(60)),
        None,
        "waiting for focus, no timer"
    );
    assert!(
        q.due(&m, t + s(61), true, &[], &[]).is_empty(),
        "re-armed on focus"
    );
    assert_eq!(q.next_due_in(&m, t + s(61)), Some(s(10)));
    assert!(q.due(&m, t + s(70), true, &[], &[]).is_empty());
    assert_eq!(q.due(&m, t + s(71), true, &[], &[]), [id]);
}

#[test]
fn hide_all_removes_toasts_but_not_notifications() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    add(&mut m, &mut q, spec("a"), t0());
    add(&mut m, &mut q, spec("b"), t0());
    q.hide_all();
    assert!(q.visible().is_empty());
    assert_eq!(q.next_due_in(&m, t0()), None);
    assert_eq!(m.items().len(), 2);
}

#[test]
fn next_due_in_reports_the_earliest_timer() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let t = t0();
    let s = Duration::from_secs;
    add(&mut m, &mut q, with_severity("info", Severity::Info), t);
    add(
        &mut m,
        &mut q,
        with_severity("err", Severity::Error),
        t + s(3),
    );
    assert_eq!(q.next_due_in(&m, t + s(4)), Some(s(6)));
    assert_eq!(q.next_due_in(&m, t + s(40)), Some(Duration::ZERO));
}

#[test]
fn a_removed_notification_leaves_the_queue() {
    let (mut m, mut q) = (NotificationModel::default(), ToastQueue::default());
    let (id, _) = add(&mut m, &mut q, spec("gone"), t0());
    q.on_removed(id);
    assert!(q.visible().is_empty());
}
