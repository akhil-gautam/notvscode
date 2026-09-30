//! Portable threads: what the next agent is told when a thread changes hands. Agents cannot
//! read each other's sessions, so the thread's own record is rendered as a transcript and
//! sent ahead of the user's first message to the new agent.
use crate::model::{Entry, Part, Thread, ToolContent};
use std::fmt::Write;

/// Characters of transcript handed over at most; older entries are dropped first.
pub const HANDOFF_MAX_CHARS: usize = 24_000;

const OMITTED: &str = "(Earlier messages omitted.)\n\n";

fn entry_text(thread: &Thread, entry: &Entry) -> Option<String> {
    let agent = |run: usize| {
        thread
            .runs
            .get(run)
            .map(|r| r.agent_name.as_str())
            .unwrap_or("Agent")
    };
    match entry {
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
                        let status = format!("{:?}", call.status).to_lowercase();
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
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mut kept = Vec::new();
    let mut size = 0;
    for p in parts.iter().rev() {
        if size + p.len() + 1 > max_chars && !kept.is_empty() {
            break;
        }
        size += p.len() + 1;
        kept.push(p.as_str());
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
    out.push_str("</conversation-so-far>");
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
