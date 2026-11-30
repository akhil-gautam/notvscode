//! The agent's slash commands (ACP `available_commands_update`): a command runs when its text,
//! `/name args`, is sent as an ordinary message. The panel's `/` menu lists them.
use nv_acp::schema::v1::{AvailableCommandInput, AvailableCommandsUpdate};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    /// What to type after the name (`<instructions>`), when the agent says.
    pub hint: Option<String>,
}

/// The update's commands: the whole list (an update replaces the last one), sorted by name,
/// without nameless ones.
pub fn from_update(update: &AvailableCommandsUpdate) -> Vec<SlashCommand> {
    let mut out: Vec<SlashCommand> = update
        .available_commands
        .iter()
        .filter(|c| !c.name.trim().is_empty())
        .map(|c| SlashCommand {
            name: c.name.clone(),
            description: c.description.clone(),
            hint: c.input.as_ref().and_then(|i| match i {
                AvailableCommandInput::Unstructured(u) => {
                    (!u.hint.trim().is_empty()).then(|| u.hint.clone())
                }
                #[allow(unreachable_patterns)]
                _ => None,
            }),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// The commands a `/` prefix names: `/na` -> those whose name starts with `na` (ignoring
/// case). `None` while no command name is being typed: the text does not start with `/`, or
/// the cursor is not in its first word (a space after the name starts the arguments).
pub fn filter<'a>(
    all: &'a [SlashCommand],
    text: &str,
    cursor: usize,
) -> Option<Vec<&'a SlashCommand>> {
    let word = first_word(text);
    let prefix = word.strip_prefix('/')?.to_lowercase();
    if cursor == 0 || cursor > word.len() {
        return None;
    }
    Some(
        all.iter()
            .filter(|c| c.name.to_lowercase().starts_with(&prefix))
            .collect(),
    )
}

/// The text up to its first whitespace.
pub fn first_word(text: &str) -> &str {
    text.split(char::is_whitespace).next().unwrap_or("")
}

/// `text` with its first word replaced by `/name` and a space; the cursor after the space.
pub fn complete(text: &str, name: &str) -> (String, usize) {
    let rest = text[first_word(text).len()..].trim_start();
    let head = format!("/{name} ");
    let cursor = head.len();
    (format!("{head}{rest}"), cursor)
}
