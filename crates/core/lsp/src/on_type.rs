//! On-type formatting (LSP `textDocument/onTypeFormatting`): which characters trigger a
//! request and what it asks. Only the first provider's triggers count.
use lsp_types::{
    DocumentOnTypeFormattingParams, FormattingOptions, Position, TextDocumentIdentifier,
    TextDocumentPositionParams, Uri,
};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Triggers {
    pub first: String,
    pub more: Vec<String>,
}

impl Triggers {
    /// From a server's capability value or a registration's options
    /// (`firstTriggerCharacter`, `moreTriggerCharacter`).
    pub fn from_options(v: &Value) -> Option<Triggers> {
        let first = v.get("firstTriggerCharacter")?.as_str()?.to_string();
        let more = v
            .get("moreTriggerCharacter")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Some(Triggers { first, more })
    }

    pub fn from_capability(cap: &lsp_types::DocumentOnTypeFormattingOptions) -> Triggers {
        Triggers {
            first: cap.first_trigger_character.clone(),
            more: cap.more_trigger_character.clone().unwrap_or_default(),
        }
    }

    /// `ch` (the last character typed) triggers a request.
    pub fn is_trigger(&self, ch: char) -> bool {
        let mut buf = [0u8; 4];
        let s: &str = ch.encode_utf8(&mut buf);
        self.first == s || self.more.iter().any(|m| m == s)
    }
}

pub fn params(
    uri: Uri,
    position: Position,
    ch: char,
    tab_size: u32,
    insert_spaces: bool,
) -> DocumentOnTypeFormattingParams {
    DocumentOnTypeFormattingParams {
        text_document_position: TextDocumentPositionParams::new(
            TextDocumentIdentifier::new(uri),
            position,
        ),
        ch: ch.to_string(),
        options: FormattingOptions {
            tab_size,
            insert_spaces,
            ..Default::default()
        },
    }
}
