//! Portable threads: what the next agent is told when a thread changes hands. Agents cannot
//! read each other's sessions, so the thread's own record is rendered as a transcript and
//! sent ahead of the user's first message to the new agent.
use crate::model::{Entry, Part, Thread, ToolContent, ToolStatus};
use std::fmt::Write;

/// Bytes of transcript handed over at most (UTF-8, so a little fewer characters); older
/// entries are dropped first, and an entry too long on its own keeps its start and end.
pub const HANDOFF_MAX_CHARS: usize = 24_000;

const OMITTED: &str = "(Earlier messages omitted.)\n\n";
const CLOSE: &str = "</conversation-so-far>";

fn status_words(status: ToolStatus) -> &'static str {
    match status {
        ToolStatus::Pending => "pending",
        ToolStatus::InProgress => "in progress",
        ToolStatus::Completed => "completed",
        ToolStatus::Failed => "failed",
    }
}

/// `text` cut to about `budget` bytes: its start and its end, with a marker between.
fn clip(text: &str, budget: usize) -> String {
    let half = budget / 2;
    let mut head = half.min(text.len());
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len().saturating_sub(half).max(head);
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!(
        "{}\n\n(… {} bytes omitted …)\n\n{}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}

fn entry_text(thread: &Thread, entry: &Entry) -> Option<String> {
    let agent = |run: usize| {
        thread
            .runs
            .get(run)
            .map(|r| r.agent_name.as_str())
            .unwrap_or("Agent")
    };
    match entry {
        Entry::User {
            text, attachments, ..
        } if !attachments.is_empty() => Some(format!(
            "## User\n\n{}\n\n[attached: {}]\n",
            text.trim_end(),
            attachments.join(", ")
        )),
        Entry::User { text, .. } => Some(format!("## User\n\n{}\n", text.trim_end())),
        Entry::Agent { run, parts, .. } => {
            let mut out = format!("## {}\n\n", agent(*run));
            for part in parts {
                match part {
                    Part::Text { text } => {
                        let _ = writeln!(out, "{}\n", text.trim_end());
                    }
                    // Private reasoning stays with the agent that had it.
                    Part::Thought { .. } => {}
                    Part::Tool(call) => {
                        let status = status_words(call.status);
                        let _ = write!(out, "- Tool: {} ({status})", call.title);
                        let files: Vec<String> = call
                            .content
                            .iter()
                            .filter_map(|c| match c {
                                ToolContent::Diff { path, .. } => Some(path.display().to_string()),
                                _ => None,
                            })
                            .collect();
                        if !files.is_empty() {
                            let _ = write!(out, " changed {}", files.join(", "));
                        }
                        out.push('\n');
                    }
                }
            }
            Some(out.trim_end().to_string() + "\n")
        }
        Entry::Notice { .. } => None,
    }
}

/// The transcript of `thread`'s entries before `upto` (an index into `entries`), newest
/// kept when it exceeds `max_chars`. `None` when there is nothing to hand over.
pub fn transcript(thread: &Thread, upto: usize, max_chars: usize) -> Option<String> {
    let parts: Vec<String> = thread.entries[..upto.min(thread.entries.len())]
        .iter()
        .filter_map(|e| entry_text(thread, e))
        // A message quoting the closing tag must not end the transcript early.
        .map(|t| t.replace(CLOSE, "</conversation-so-far\u{200b}>"))
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mut kept: Vec<std::borrow::Cow<str>> = Vec::new();
    let mut size = 0;
    for p in parts.iter().rev() {
        if size + p.len() + 1 > max_chars {
            if kept.is_empty() {
                // The newest entry alone is too long: its start and end go.
                kept.push(clip(p, max_chars.saturating_sub(64)).into());
            }
            break;
        }
        size += p.len() + 1;
        kept.push(p.as_str().into());
    }
    let omitted = kept.len() < parts.len();
    kept.reverse();
    let mut out = String::from(
        "<conversation-so-far>\nThis conversation was started with another coding agent. \
         Continue it from where it left off; the transcript so far follows.\n\n",
    );
    if omitted {
        out.push_str(OMITTED);
    }
    out.push_str(&kept.join("\n"));
    out.push_str(CLOSE);
    Some(out)
}

/// The transcript to hand the thread's current run: everything the earlier runs recorded.
pub fn for_current_run(thread: &Thread) -> Option<String> {
    let run = thread.current_run();
    if run == 0 {
        return None;
    }
    let upto = thread
        .entries
        .iter()
        .position(|e| match e {
            Entry::User { run: r, .. } | Entry::Agent { run: r, .. } => *r >= run,
            Entry::Notice { run: r, .. } => r.is_some_and(|r| r >= run),
        })
        .unwrap_or(thread.entries.len());
    transcript(thread, upto, HANDOFF_MAX_CHARS)
}
