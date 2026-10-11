use nv_output::{
    ChannelId, ChannelKind, LogLevel, MAX_CHANNEL_BYTES, MAX_LINE_BYTES, MAX_TOTAL_BYTES, OutputHub,
};

fn hub_with(id: &str) -> (OutputHub, ChannelId) {
    let mut hub = OutputHub::new();
    let id = ChannelId(id.to_string());
    hub.channel(id.clone(), id.0.as_str(), ChannelKind::Plain);
    (hub, id)
}

fn texts(hub: &OutputHub, id: &ChannelId) -> Vec<String> {
    hub.get(id)
        .unwrap()
        .lines()
        .map(|l| l.text.clone())
        .collect()
}

#[test]
fn the_ring_buffer_drops_the_oldest_lines_and_never_exceeds_its_bound() {
    let (mut hub, id) = hub_with("git");
    for i in 0..100_000 {
        // 100 bytes: a 6-digit number and padding.
        let line = format!("{i:06}{}", "x".repeat(94));
        hub.append_text(&id, line.as_bytes());
        if i % 1000 == 999 {
            assert!(hub.get(&id).unwrap().byte_len() <= MAX_CHANNEL_BYTES);
        }
    }
    let channel = hub.get(&id).unwrap();
    assert!(channel.byte_len() <= MAX_CHANNEL_BYTES);
    let numbers: Vec<usize> = channel
        .lines()
        .map(|l| l.text[..6].parse().unwrap())
        .collect();
    assert_ne!(numbers[0], 0);
    assert_eq!(*numbers.last().unwrap(), 99_999);
    assert!(numbers.windows(2).all(|w| w[1] == w[0] + 1));
    // The ring is nearly full: older lines were dropped only for room.
    assert!(channel.byte_len() > MAX_CHANNEL_BYTES - 200);
}

#[test]
fn invalid_utf8_and_huge_lines_are_kept_lossily_and_cut() {
    let (mut hub, id) = hub_with("git");
    hub.append_text(&id, b"a\xffb\n");
    assert_eq!(texts(&hub, &id), ["a\u{fffd}b"]);

    hub.clear(&id);
    hub.append_text(&id, "é".repeat(1 << 19).as_bytes());
    let lines = texts(&hub, &id);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].len() <= MAX_LINE_BYTES);
    assert!(lines[0].ends_with('…'));

    // Invalid bytes become three-byte replacement characters: still within the bound.
    hub.clear(&id);
    hub.append_text(&id, &vec![0xffu8; 1 << 20]);
    let lines = texts(&hub, &id);
    assert!(lines[0].len() <= MAX_LINE_BYTES);
    assert!(lines[0].ends_with('…'));

    hub.clear(&id);
    hub.append_text(&id, b"one\r\ntwo\nthree");
    assert_eq!(texts(&hub, &id), ["one", "two", "three"]);
    hub.append_text(&id, b"\nx\n");
    assert_eq!(texts(&hub, &id), ["one", "two", "three", "", "x"]);
}

#[test]
fn generation_changes_on_append_and_clear_only() {
    let (mut hub, id) = hub_with("git");
    let g0 = hub.get(&id).unwrap().generation();
    hub.append_text(&id, b"a\nb\n");
    let g1 = hub.get(&id).unwrap().generation();
    assert_ne!(g0, g1);
    assert_eq!(hub.get(&id).unwrap().generation(), g1);
    hub.append_log(&id, LogLevel::Info, "m", 0);
    let g2 = hub.get(&id).unwrap().generation();
    assert_ne!(g1, g2);
    hub.clear(&id);
    assert_ne!(hub.get(&id).unwrap().generation(), g2);
    // Reading and listing do not move it.
    let g3 = hub.get(&id).unwrap().generation();
    let _ = hub.channels();
    assert_eq!(hub.get(&id).unwrap().generation(), g3);
}

#[test]
fn channels_are_listed_sorted_by_label_and_created_once() {
    let mut hub = OutputHub::new();
    hub.channel(ChannelId("lsp".into()), "Rust Analyzer", ChannelKind::Log);
    hub.channel(ChannelId("git".into()), "Git", ChannelKind::Log);
    hub.channel(ChannelId("agents".into()), "agents", ChannelKind::Plain);
    hub.append_text(&ChannelId("git".into()), b"keep");
    // A second create keeps the first label, kind and content.
    hub.channel(ChannelId("git".into()), "Other", ChannelKind::Plain);
    let infos = hub.channels();
    let labels: Vec<&str> = infos.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["agents", "Git", "Rust Analyzer"]);
    assert_eq!(infos[1].kind, ChannelKind::Log);
    assert_eq!(texts(&hub, &ChannelId("git".into())), ["keep"]);
    hub.remove(&ChannelId("git".into()));
    assert!(hub.get(&ChannelId("git".into())).is_none());
    assert_eq!(hub.channels().len(), 2);
}

#[test]
fn a_log_line_carries_its_level() {
    let (mut hub, id) = hub_with("git");
    hub.append_log(&id, LogLevel::Warning, "careful", 1_700_000_000_123);
    let line = hub.get(&id).unwrap().lines().next().unwrap();
    assert_eq!(line.level, Some(LogLevel::Warning));
    assert!(line.text.ends_with(" [warning] careful"), "{}", line.text);
}

#[test]
fn all_channels_together_stay_within_the_total_bound() {
    let mut hub = OutputHub::new();
    let ids: Vec<ChannelId> = (0..12).map(|i| ChannelId(format!("c{i}"))).collect();
    for id in &ids {
        hub.channel(id.clone(), &id.0, ChannelKind::Plain);
    }
    let line = vec![b'y'; 1000];
    for _ in 0..2500 {
        for id in &ids {
            hub.append_text(id, &line);
        }
    }
    let total: usize = ids.iter().map(|i| hub.get(i).unwrap().byte_len()).sum();
    assert!(total <= MAX_TOTAL_BYTES, "{total}");
    // Writes to an unknown channel are dropped, not created.
    hub.append_text(&ChannelId("nope".into()), b"x");
    assert!(hub.get(&ChannelId("nope".into())).is_none());
}
