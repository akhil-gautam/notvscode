use nv_output::{
    ChannelGroup, ChannelId, ChannelKind, LINE_OVERHEAD, LogLevel, MAX_CHANNEL_BYTES,
    MAX_LINE_BYTES, MAX_TOTAL_BYTES, OutputHub,
};

fn hub_with(id: &str) -> (OutputHub, ChannelId) {
    let mut hub = OutputHub::new();
    let id = ChannelId(id.to_string());
    hub.channel(
        id.clone(),
        id.0.as_str(),
        ChannelKind::Plain,
        ChannelGroup::Core,
    );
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
        hub.append_text(&id, format!("{line}\n").as_bytes());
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
    // The newline ends "three" (it does not start a blank line of its own).
    hub.append_text(&id, b"\nx\n");
    assert_eq!(texts(&hub, &id), ["one", "two", "three", "x"]);
}

#[test]
fn an_empty_append_keeps_a_crlf_split_across_texts_one_break() {
    let (mut hub, id) = hub_with("git");
    hub.append_text(&id, b"a\r");
    hub.append_text(&id, b"");
    hub.append_text(&id, b"\nb\n");
    assert_eq!(texts(&hub, &id), ["a", "b"]);
}

#[test]
fn one_channel_is_looked_up_without_listing_them_all() {
    let (hub, id) = hub_with("git");
    assert_eq!(hub.info(&id).map(|i| i.label.as_str()), Some("git"));
    assert!(hub.info(&ChannelId("nope".into())).is_none());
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
fn channels_are_listed_by_group_then_label_and_created_once() {
    let mut hub = OutputHub::new();
    hub.channel(
        ChannelId("lsp".into()),
        "Rust Analyzer",
        ChannelKind::Log,
        ChannelGroup::Extension,
    );
    hub.channel(
        ChannelId("user".into()),
        "Mine",
        ChannelKind::Plain,
        ChannelGroup::User,
    );
    hub.channel(
        ChannelId("git".into()),
        "Git",
        ChannelKind::Log,
        ChannelGroup::Extension,
    );
    hub.channel(
        ChannelId("agents".into()),
        "agents",
        ChannelKind::Plain,
        ChannelGroup::Core,
    );
    hub.append_text(&ChannelId("git".into()), b"keep");
    // A second create keeps the first label, kind, group and content.
    hub.channel(
        ChannelId("git".into()),
        "Other",
        ChannelKind::Plain,
        ChannelGroup::User,
    );
    // The dropdown: extension channels, core, user; each group by label.
    let infos = hub.channels();
    let labels: Vec<&str> = infos.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Git", "Rust Analyzer", "agents", "Mine"]);
    assert_eq!(infos[0].kind, ChannelKind::Log);
    assert_eq!(infos[0].group.menu_group(), "0_ext_outputchannels");
    assert_eq!(infos[2].group.menu_group(), "1_core_outputchannels");
    assert_eq!(infos[3].group.menu_group(), "2_user_outputchannels");
    // "Show Output Channels...": the order they were registered in.
    let registered: Vec<String> = hub.registered().into_iter().map(|i| i.label).collect();
    assert_eq!(registered, ["Rust Analyzer", "Mine", "Git", "agents"]);
    assert_eq!(texts(&hub, &ChannelId("git".into())), ["keep"]);
    hub.remove(&ChannelId("git".into()));
    assert!(hub.get(&ChannelId("git".into())).is_none());
    assert_eq!(hub.channels().len(), 3);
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
        hub.channel(id.clone(), &id.0, ChannelKind::Plain, ChannelGroup::Core);
    }
    let mut line = vec![b'y'; 1000];
    line.push(b'\n');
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

/// Every line costs its text plus a fixed overhead, so blank lines and one-byte lines are
/// bounded by the byte bound too (a flood of `\n` once kept every line).
#[test]
fn a_flood_of_blank_and_tiny_lines_stays_within_the_bound() {
    let (mut hub, id) = hub_with("flood");
    // 10 MB of newlines, in the sizes a pipe delivers.
    let chunk = vec![b'\n'; 64 * 1024];
    for _ in 0..40 {
        hub.append_text(&id, &chunk);
    }
    let ch = hub.get(&id).unwrap();
    assert!(ch.byte_len() <= MAX_CHANNEL_BYTES);
    assert!(
        ch.len() <= MAX_CHANNEL_BYTES / LINE_OVERHEAD,
        "{}",
        ch.len()
    );
    assert!(
        ch.len() > MAX_CHANNEL_BYTES / LINE_OVERHEAD - 2,
        "the ring is kept full"
    );
    // The memory really held (deque slots and text capacity) is within a small multiple of the bound.
    assert!(
        ch.heap_bytes() <= 2 * MAX_CHANNEL_BYTES,
        "{}",
        ch.heap_bytes()
    );

    // One-byte lines.
    hub.clear(&id);
    let ones: Vec<u8> = b"x\n".repeat(32 * 1024);
    for _ in 0..40 {
        hub.append_text(&id, &ones);
    }
    let ch = hub.get(&id).unwrap();
    assert!(ch.byte_len() <= MAX_CHANNEL_BYTES);
    assert_eq!(ch.byte_len(), ch.len() * (1 + LINE_OVERHEAD));
    assert!(
        ch.heap_bytes() <= 2 * MAX_CHANNEL_BYTES,
        "{}",
        ch.heap_bytes()
    );
}

#[test]
fn the_whole_hub_bounds_its_real_memory_under_a_line_flood() {
    let mut hub = OutputHub::new();
    let ids: Vec<ChannelId> = (0..20).map(|i| ChannelId(format!("c{i}"))).collect();
    for id in &ids {
        hub.channel(id.clone(), &id.0, ChannelKind::Plain, ChannelGroup::Core);
    }
    let chunk = b"\n".repeat(64 * 1024);
    for _ in 0..8 {
        for id in &ids {
            hub.append_text(id, &chunk);
        }
    }
    let accounted: usize = ids.iter().map(|i| hub.get(i).unwrap().byte_len()).sum();
    let heap: usize = ids.iter().map(|i| hub.get(i).unwrap().heap_bytes()).sum();
    assert!(accounted <= MAX_TOTAL_BYTES, "{accounted}");
    assert!(heap <= 2 * MAX_TOTAL_BYTES, "{heap}");
}

#[test]
fn a_lone_carriage_return_ends_a_line_too() {
    let (mut hub, id) = hub_with("cr");
    hub.append_text(&id, b"a\rb\r\nc\r\rd\n");
    assert_eq!(texts(&hub, &id), ["a", "b", "c", "", "d"]);
}

#[test]
fn trimming_moves_the_generation_and_counts_dropped_lines() {
    let mut hub = OutputHub::new();
    let ids: Vec<ChannelId> = (0..10).map(|i| ChannelId(format!("c{i}"))).collect();
    for id in &ids {
        hub.channel(id.clone(), &id.0, ChannelKind::Plain, ChannelGroup::Core);
    }
    let mut line = vec![b'z'; 8000];
    line.push(b'\n');
    let snapshot = |hub: &OutputHub| -> Vec<(u64, u64)> {
        ids.iter()
            .map(|i| {
                let c = hub.get(i).unwrap();
                (c.generation(), c.dropped_lines())
            })
            .collect()
    };
    // The first channel is full, so it is the largest when the others push the total over.
    for _ in 0..(MAX_CHANNEL_BYTES / 8001 + 5) {
        hub.append_text(&ids[0], &line);
    }
    let mut foreign_trims = 0;
    for round in 0..(MAX_CHANNEL_BYTES / 8001 + 5) {
        for (n, id) in ids.iter().enumerate().skip(1) {
            let before = snapshot(&hub);
            hub.append_text(id, &line);
            let after = snapshot(&hub);
            for (m, (b, a)) in before.iter().zip(&after).enumerate() {
                if a.1 != b.1 {
                    assert_ne!(
                        a.0, b.0,
                        "round {round}: dropped lines without a new generation"
                    );
                    if m != n {
                        foreign_trims += 1;
                    }
                }
            }
        }
    }
    assert!(foreign_trims > 0, "the total bound trimmed another channel");
    let total: usize = ids.iter().map(|i| hub.get(i).unwrap().byte_len()).sum();
    assert!(total <= MAX_TOTAL_BYTES);
}

/// An append without a trailing newline continues the last line (VS Code's `append`), so a
/// producer that forwards raw pipe chunks does not break lines at read boundaries.
#[test]
fn an_append_without_a_newline_continues_the_last_line() {
    let (mut hub, id) = hub_with("raw");
    hub.append_text(&id, b"abc");
    assert_eq!(texts(&hub, &id), ["abc"], "shown at once");
    hub.append_text(&id, b"def\nghi");
    assert_eq!(texts(&hub, &id), ["abcdef", "ghi"]);
    hub.append_text(&id, b"jkl");
    hub.append_text(&id, b"\n");
    assert_eq!(texts(&hub, &id), ["abcdef", "ghijkl"]);
    // The next text starts a new line.
    hub.append_text(&id, b"mno\n");
    assert_eq!(texts(&hub, &id), ["abcdef", "ghijkl", "mno"]);
    // A multi-byte character split across two appends is one character.
    hub.append_text(&id, &"é".as_bytes()[..1]);
    hub.append_text(&id, &"é".as_bytes()[1..]);
    assert_eq!(texts(&hub, &id).last().unwrap(), "é");
}

#[test]
fn a_crlf_split_across_two_appends_adds_no_empty_line() {
    let (mut hub, id) = hub_with("crlf");
    hub.append_text(&id, b"one\r");
    hub.append_text(&id, b"\ntwo\r\n");
    assert_eq!(texts(&hub, &id), ["one", "two"]);
    // A CR alone, then text, is a line break and a new line.
    hub.append_text(&id, b"three\r");
    hub.append_text(&id, b"four\n");
    assert_eq!(texts(&hub, &id), ["one", "two", "three", "four"]);
    // A log line closes an open one, and a pending CR does not eat its own text.
    hub.append_text(&id, b"open");
    hub.append_log(&id, LogLevel::Info, "m", 0);
    hub.append_text(&id, b"next\n");
    let all = texts(&hub, &id);
    assert_eq!(all[4], "open");
    assert!(all[5].ends_with("[info] m"));
    assert_eq!(all[6], "next");
}

#[test]
fn a_continued_line_stays_cut_and_bounded() {
    let (mut hub, id) = hub_with("long");
    for _ in 0..100 {
        hub.append_text(&id, &vec![b'x'; 8192]);
    }
    let ch = hub.get(&id).unwrap();
    assert_eq!(ch.len(), 1);
    let line = ch.lines().next().unwrap();
    assert!(line.text.len() <= MAX_LINE_BYTES && line.text.ends_with('…'));
    assert_eq!(ch.byte_len(), line.text.len() + LINE_OVERHEAD);
    // The newline ends it; what follows is a line of its own.
    hub.append_text(&id, b"\nafter\n");
    assert_eq!(texts(&hub, &id).last().unwrap(), "after");
    // Clearing forgets the open line.
    hub.append_text(&id, b"open");
    hub.clear(&id);
    hub.append_text(&id, b"fresh\n");
    assert_eq!(texts(&hub, &id), ["fresh"]);
}

/// FW-6 (C1 N-1): a log line keeps no slack from formatting. Lines of 2^k + 1 bytes are the
/// worst case for a doubling buffer; each is held at (about) its length, and the channel's
/// real memory stays within the bound's small multiple.
#[test]
fn log_lines_hold_their_length_not_formattings_slack() {
    let (mut hub, id) = hub_with("log");
    // "2024-01-01 00:00:00.000 [info] " is 31 bytes.
    let prefix = nv_output::format_log_line_at(0, 0, LogLevel::Info, "").len();
    for k in 5..14 {
        let message = "m".repeat((1usize << k) + 1 - prefix);
        for _ in 0..(MAX_CHANNEL_BYTES >> k) {
            hub.append_log(&id, LogLevel::Info, &message, 0);
        }
        let ch = hub.get(&id).unwrap();
        for line in ch.lines() {
            let len = line.text.len();
            assert!(
                line.text.capacity() <= len + len / 8,
                "a {len}-byte line holds {}",
                line.text.capacity()
            );
        }
        assert!(
            ch.heap_bytes() <= 2 * MAX_CHANNEL_BYTES,
            "{}",
            ch.heap_bytes()
        );
    }
}
