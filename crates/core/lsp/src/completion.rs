//! Completion (VS Code `suggest.ts` and `completionModel.ts`): a server's items made
//! suggestions over byte ranges, and the model that filters and ranks them as the word
//! before the cursor changes.
use crate::fuzzy::{FuzzyOptions, FuzzyScore, any_score, fuzzy_score, fuzzy_score_graceful};
use crate::position::to_byte_range;
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionParams, CompletionResponse, CompletionTextEdit,
    InsertTextFormat, request::Request,
};
use nv_text::Rope;
use serde_json::Value;
use std::cmp::Ordering;
use std::ops::Range;

/// Past this many items the model filters without the typo-tolerant scorer.
const GRACEFUL_LIMIT: usize = 2000;

/// `textDocument/completion` with its reply as JSON: lsp-types has no `itemDefaults`, which
/// [`parse_response`] fills in.
pub enum CompletionRequest {}

impl Request for CompletionRequest {
    type Params = CompletionParams;
    type Result = Option<Value>;
    const METHOD: &'static str = "textDocument/completion";
}

/// A completion reply: an item array or a list, whose `itemDefaults` (LSP 3.17:
/// `commitCharacters`, `editRange`, `insertTextFormat`, `insertTextMode`, `data`) apply to
/// items without their own. An item the defaults' range applies to inserts its
/// `textEditText`, else its label. Items that do not parse are dropped.
pub fn parse_response(value: Value) -> Option<CompletionResponse> {
    let (items, incomplete, defaults) = match value {
        Value::Array(items) => (items, false, None),
        Value::Object(mut list) => {
            let items = match list.remove("items") {
                Some(Value::Array(items)) => items,
                _ => Vec::new(),
            };
            let incomplete = list.get("isIncomplete").and_then(Value::as_bool) == Some(true);
            (items, incomplete, list.remove("itemDefaults"))
        }
        _ => return None,
    };
    let items = items
        .into_iter()
        .filter_map(|mut item| {
            if let (Some(Value::Object(d)), Value::Object(o)) = (&defaults, &mut item) {
                for key in [
                    "commitCharacters",
                    "insertTextFormat",
                    "insertTextMode",
                    "data",
                ] {
                    if let Some(v) = d.get(key)
                        && !o.contains_key(key)
                    {
                        o.insert(key.into(), v.clone());
                    }
                }
                if let Some(range) = d.get("editRange")
                    && !o.contains_key("textEdit")
                {
                    let text = o
                        .get("textEditText")
                        .or_else(|| o.get("label"))
                        .cloned()
                        .unwrap_or_default();
                    let edit = match range.get("insert") {
                        Some(insert) => serde_json::json!({
                            "newText": text,
                            "insert": insert,
                            "replace": range.get("replace").unwrap_or(insert),
                        }),
                        None => serde_json::json!({ "newText": text, "range": range }),
                    };
                    o.insert("textEdit".into(), edit);
                }
            }
            serde_json::from_value::<CompletionItem>(item).ok()
        })
        .collect();
    Some(CompletionResponse::List(lsp_types::CompletionList {
        is_incomplete: incomplete,
        items,
    }))
}

/// One completion item, its ranges in bytes of the document it was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    /// The item as the server sent it (and, once resolved, as it resolved it).
    pub item: CompletionItem,
    /// What accepting inserts over: from the word start to the cursor, or the item's range.
    pub insert: Range<usize>,
    /// What accepting with `editor.suggest.insertMode: replace` (or Shift+Enter) replaces.
    pub replace: Range<usize>,
    /// The text to insert, a snippet when [`Suggestion::is_snippet`].
    pub text: String,
    pub is_snippet: bool,
    /// `completionItem/resolve` has filled it in.
    pub resolved: bool,
}

impl Suggestion {
    /// A suggestion for `item`, asked for at `cursor`, whose word (VS Code's default
    /// ranges) is `word`: an item without a text edit inserts from the word start to the
    /// cursor, or replaces to the word end. `None` for an item VS Code drops as invalid:
    /// no label, or a range off the cursor's line or over several lines, or insert and
    /// replace ranges that start apart.
    pub fn from_lsp(
        item: CompletionItem,
        rope: &Rope,
        cursor: usize,
        word: Range<usize>,
    ) -> Option<Suggestion> {
        if item.label.is_empty() {
            return None;
        }
        let line = rope.byte_to_line(cursor);
        let on_line = |r: &Range<usize>| {
            rope.byte_to_line(r.start) == line && rope.byte_to_line(r.end) == line
        };
        let (insert, replace, text) = match &item.text_edit {
            Some(CompletionTextEdit::Edit(e)) => {
                let r = to_byte_range(rope, &e.range);
                (r.clone(), r, e.new_text.clone())
            }
            Some(CompletionTextEdit::InsertAndReplace(e)) => (
                to_byte_range(rope, &e.insert),
                to_byte_range(rope, &e.replace),
                e.new_text.clone(),
            ),
            None => {
                let start = word.start.min(cursor);
                (
                    start..cursor,
                    start..word.end.max(cursor),
                    item.insert_text
                        .clone()
                        .unwrap_or_else(|| item.label.clone()),
                )
            }
        };
        if !on_line(&insert) || !on_line(&replace) || insert.start != replace.start {
            return None;
        }
        Some(Suggestion {
            is_snippet: item.insert_text_format == Some(InsertTextFormat::SNIPPET),
            insert,
            replace,
            text,
            resolved: false,
            item,
        })
    }

    /// The suggestions of a completion reply, and whether the list is incomplete (typing
    /// asks again instead of filtering).
    pub fn from_response(
        response: CompletionResponse,
        rope: &Rope,
        cursor: usize,
        word: Range<usize>,
    ) -> (Vec<Suggestion>, bool) {
        let (items, incomplete) = match response {
            CompletionResponse::Array(items) => (items, false),
            CompletionResponse::List(list) => (list.items, list.is_incomplete),
        };
        let items = items
            .into_iter()
            .filter_map(|i| Suggestion::from_lsp(i, rope, cursor, word.clone()))
            .collect();
        (items, incomplete)
    }

    /// `CompletionItemKind` in VS Code's numbering (`languages.CompletionItemKind`), which
    /// breaks ties in the sort; an item without a kind is a property, as in VS Code.
    pub fn kind(&self) -> u8 {
        vscode_kind(self.item.kind)
    }
}

/// An LSP completion kind in VS Code's numbering (the language client's
/// `asCompletionItemKind`, then `CompletionItemKind.from`).
pub fn vscode_kind(kind: Option<CompletionItemKind>) -> u8 {
    const K: [(CompletionItemKind, u8); 25] = [
        (CompletionItemKind::METHOD, 0),
        (CompletionItemKind::FUNCTION, 1),
        (CompletionItemKind::CONSTRUCTOR, 2),
        (CompletionItemKind::FIELD, 3),
        (CompletionItemKind::VARIABLE, 4),
        (CompletionItemKind::CLASS, 5),
        (CompletionItemKind::STRUCT, 6),
        (CompletionItemKind::INTERFACE, 7),
        (CompletionItemKind::MODULE, 8),
        (CompletionItemKind::PROPERTY, 9),
        (CompletionItemKind::EVENT, 10),
        (CompletionItemKind::OPERATOR, 11),
        (CompletionItemKind::UNIT, 12),
        (CompletionItemKind::VALUE, 13),
        (CompletionItemKind::CONSTANT, 14),
        (CompletionItemKind::ENUM, 15),
        (CompletionItemKind::ENUM_MEMBER, 16),
        (CompletionItemKind::KEYWORD, 17),
        (CompletionItemKind::TEXT, 18),
        (CompletionItemKind::COLOR, 19),
        (CompletionItemKind::FILE, 20),
        (CompletionItemKind::REFERENCE, 21),
        (CompletionItemKind::FOLDER, 23),
        (CompletionItemKind::TYPE_PARAMETER, 24),
        (CompletionItemKind::SNIPPET, 28),
    ];
    kind.and_then(|k| K.iter().find(|(l, _)| *l == k).map(|(_, v)| *v))
        .unwrap_or(9)
}

/// `CompletionItem` sorting before any filtering (`defaultComparator`): by `sortText`
/// when both have one, then label, then kind.
fn provider_order(a: &Suggestion, b: &Suggestion) -> Ordering {
    let low = |s: &Suggestion| s.item.sort_text.as_ref().map(|t| t.to_lowercase());
    if let (Some(x), Some(y)) = (low(a), low(b)) {
        match x.cmp(&y) {
            Ordering::Equal => {}
            o => return o,
        }
    }
    a.item
        .label
        .cmp(&b.item.label)
        .then_with(|| a.kind().cmp(&b.kind()))
}

/// A stable merge sort that, unlike `sort_by`, may not panic when `cmp` is no total order:
/// [`provider_order`] is not (one item's `sortText` is ignored against one without).
fn merge_sort<T>(mut v: Vec<T>, cmp: &dyn Fn(&T, &T) -> Ordering) -> Vec<T> {
    if v.len() <= 1 {
        return v;
    }
    let right = v.split_off(v.len() / 2);
    let (left, right) = (merge_sort(v, cmp), merge_sort(right, cmp));
    let mut out = Vec::with_capacity(left.len() + right.len());
    let (mut left, mut right) = (left.into_iter().peekable(), right.into_iter().peekable());
    while let (Some(l), Some(r)) = (left.peek(), right.peek()) {
        let next = if cmp(r, l) == Ordering::Less {
            right.next()
        } else {
            left.next()
        };
        out.extend(next);
    }
    out.extend(left);
    out.extend(right);
    out
}

/// A suggestion that passed the filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Into [`CompletionModel::items`].
    pub index: usize,
    pub score: FuzzyScore,
    /// The word it was scored against: the text from its range's start to the cursor.
    pub word: String,
}

impl Match {
    /// The label's matched chars, as char ranges of the label.
    pub fn highlights(&self) -> Vec<Range<usize>> {
        self.score.matches()
    }
}

/// `editor.snippetSuggestions` (bundle option 130) without `"none"`, which filters snippets out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnippetOrder {
    Top,
    Bottom,
    #[default]
    Inline,
}

/// `CompletionModel`: a completion reply's suggestions and those that match the text
/// typed since, best first.
#[derive(Clone, Debug)]
pub struct CompletionModel {
    items: Vec<Suggestion>,
    pub incomplete: bool,
    options: FuzzyOptions,
    /// `editor.suggest.filterGraceful`.
    pub graceful: bool,
    /// `editor.snippetSuggestions` ordering.
    pub snippet_order: SnippetOrder,
    matches: Vec<Match>,
    /// Where the last filter ran: a cursor further on filters only what matched before
    /// (`_refilterKind` 2).
    filtered_at: Option<usize>,
}

impl CompletionModel {
    /// `first_match_can_be_weak` is `!editor.suggest.matchOnWordStartOnly`.
    pub fn new(items: Vec<Suggestion>, incomplete: bool, options: FuzzyOptions) -> Self {
        let items = merge_sort(items, &provider_order);
        CompletionModel {
            items,
            incomplete,
            options,
            graceful: true,
            snippet_order: SnippetOrder::Inline,
            matches: Vec::new(),
            filtered_at: None,
        }
    }

    pub fn items(&self) -> &[Suggestion] {
        &self.items
    }

    /// For `completionItem/resolve` to fill an item in.
    pub fn item_mut(&mut self, index: usize) -> Option<&mut Suggestion> {
        self.items.get_mut(index)
    }

    /// The last [`CompletionModel::filter`]'s matches.
    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// Filters for the cursor at `cursor` (`_createCachedState`): each item is scored on
    /// the text from its range's start to the cursor, less leading whitespace (all of it
    /// whitespace, or none, matches everything), against its `filterText` or label; the
    /// matches are sorted by score and then the server's order.
    pub fn filter(&mut self, rope: &Rope, cursor: usize) -> &[Match] {
        // Typing on filters the list as it was (`_refilterKind` 2); anything else, the whole.
        let source: Vec<usize> = match self.filtered_at {
            Some(at) if at < cursor => self.matches.iter().map(|m| m.index).collect(),
            _ => (0..self.items.len()).collect(),
        };
        self.filtered_at = Some(cursor);
        let graceful = self.graceful && source.len() <= GRACEFUL_LIMIT;
        let score = |pattern: &str, start: usize, word: &str, o: FuzzyOptions| {
            if graceful {
                fuzzy_score_graceful(pattern, start, word, 0, o)
            } else {
                fuzzy_score(pattern, start, word, 0, o)
            }
        };
        let line = rope.byte_to_line(cursor.min(rope.len_bytes()));
        let mut matches = Vec::new();
        for index in source {
            let s = &self.items[index];
            let start = s.insert.start;
            let word =
                if start < cursor && cursor <= rope.len_bytes() && rope.byte_to_line(start) == line
                {
                    rope.slice(start..cursor).into_owned()
                } else {
                    String::new()
                };
            let skip = word.chars().take_while(|c| *c == ' ' || *c == '\t').count();
            let score = if skip >= word.chars().count() {
                FuzzyScore::default_score()
            } else if let Some(filter) = &s.item.filter_text {
                let Some(v) = score(&word, skip, filter, self.options) else {
                    continue;
                };
                if filter.to_lowercase() == s.item.label.to_lowercase() {
                    v
                } else {
                    // The score is the filter text's; the highlights, the label's.
                    let mut label = any_score(&word, skip, &s.item.label, 0);
                    label.score = v.score;
                    label
                }
            } else {
                match score(&word, skip, &s.item.label, self.options) {
                    Some(v) => v,
                    None => continue,
                }
            };
            matches.push(Match { index, score, word });
        }
        // `_compareCompletionItems`, `_compareCompletionItemsSnippetsUp`,
        // `_compareCompletionItemsSnippetsDown`: snippet ordering first (when Top/Bottom),
        // then score descending, then (via stable sort) provider order.
        let items = &self.items;
        let order = self.snippet_order;
        matches.sort_by(|a, b| {
            let a_snip = items[a.index].item.kind == Some(CompletionItemKind::SNIPPET);
            let b_snip = items[b.index].item.kind == Some(CompletionItemKind::SNIPPET);
            match (order, a_snip, b_snip) {
                (SnippetOrder::Top, true, false) | (SnippetOrder::Bottom, false, true) => {
                    Ordering::Less
                }
                (SnippetOrder::Top, false, true) | (SnippetOrder::Bottom, true, false) => {
                    Ordering::Greater
                }
                _ => b.score.score.cmp(&a.score.score),
            }
        });
        self.matches = matches;
        &self.matches
    }

    /// The match to select first (`SuggestMemoryService.select` with
    /// `editor.suggestSelection: first`): a preselected item among the best scored, or
    /// the first.
    pub fn selection(&self) -> usize {
        let Some(top) = self.matches.first() else {
            return 0;
        };
        self.matches
            .iter()
            .take_while(|m| m.score.score == top.score.score)
            .position(|m| self.items[m.index].item.preselect == Some(true))
            .unwrap_or(0)
    }
}
