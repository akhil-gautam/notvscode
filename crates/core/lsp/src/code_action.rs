//! Code action lists (VS Code `codeAction.ts`, `codeActionMenu.ts` and `lightBulbWidget.ts`):
//! which of a server's actions a request keeps, their order, the group headers the menu
//! shows them under, and where the light bulb goes.
use lsp_types::{CodeAction, CodeActionOrCommand};

/// `HierarchicalKind.contains`: `a` is `b` or one of its parents; `""` holds every kind.
pub fn kind_contains(a: &str, b: &str) -> bool {
    a.is_empty() || a == b || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('.'))
}

/// `HierarchicalKind.intersects`.
pub fn kind_intersects(a: &str, b: &str) -> bool {
    kind_contains(a, b) || kind_contains(b, a)
}

/// What a request asks for (`CodeActionFilter`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only actions of this kind (and its children); it is also sent as `only`.
    pub include: Option<String>,
    /// Source actions are left out unless asked for.
    pub include_source_actions: bool,
    pub only_preferred: bool,
}

impl Filter {
    /// `mayIncludeActionsOfKind`: whether a server offering `kind` is asked at all.
    pub fn may_include(&self, kind: &str) -> bool {
        !(self
            .include
            .as_ref()
            .is_some_and(|i| !kind_intersects(i, kind))
            || (!self.include_source_actions && kind_contains("source", kind)))
    }

    /// `filtersAction`: whether `action` is kept.
    pub fn allows(&self, action: &CodeAction) -> bool {
        let kind = action.kind.as_ref().map(|k| k.as_str());
        if let Some(include) = &self.include
            && !kind.is_some_and(|k| kind_contains(include, k))
        {
            return false;
        }
        if !self.include_source_actions && kind.is_some_and(|k| kind_contains("source", k)) {
            return false;
        }
        !(self.only_preferred && action.is_preferred != Some(true))
    }
}

/// A bare command is an action without a kind that runs it.
pub fn normalize(item: CodeActionOrCommand) -> CodeAction {
    match item {
        CodeActionOrCommand::CodeAction(a) => a,
        CodeActionOrCommand::Command(c) => CodeAction {
            title: c.title.clone(),
            command: Some(c),
            ..Default::default()
        },
    }
}

/// `codeActionsComparator`: actions that fix problems first, preferred ones first within
/// each part; otherwise the servers' order.
pub fn sort_actions(actions: &mut [CodeAction]) {
    let fixes = |a: &CodeAction| a.diagnostics.as_ref().is_some_and(|d| !d.is_empty());
    actions.sort_by_key(|a| (!fixes(a), a.is_preferred != Some(true)));
}

/// `hasAutoFix`: a preferred quick fix.
pub fn has_auto_fix(actions: &[CodeAction]) -> bool {
    actions.iter().any(|a| {
        a.is_preferred == Some(true)
            && a.kind
                .as_ref()
                .is_some_and(|k| kind_contains("quickfix", k.as_str()))
    })
}

/// A menu group: the kinds it holds, its header, and the codicon of its rows (`None`: the
/// light bulb).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    pub kind: &'static str,
    pub title: &'static str,
    pub icon: Option<&'static str>,
}

/// `uncategorizedCodeActionGroup`.
pub const MORE_ACTIONS: Group = Group {
    kind: "",
    title: "More Actions...",
    icon: None,
};

/// `codeActionGroups`, in the menu's order; the first that holds an action's kind takes it.
pub const GROUPS: [Group; 8] = [
    Group {
        kind: "quickfix",
        title: "Quick Fix",
        icon: None,
    },
    Group {
        kind: "refactor.extract",
        title: "Extract",
        icon: Some("wrench"),
    },
    Group {
        kind: "refactor.inline",
        title: "Inline",
        icon: Some("wrench"),
    },
    Group {
        kind: "refactor.rewrite",
        title: "Rewrite",
        icon: Some("wrench"),
    },
    Group {
        kind: "refactor.move",
        title: "Move",
        icon: Some("wrench"),
    },
    Group {
        kind: "refactor.surround",
        title: "Surround With",
        icon: Some("surround-with"),
    },
    Group {
        kind: "source",
        title: "Source Action",
        icon: Some("symbol-file"),
    },
    MORE_ACTIONS,
];

/// One row of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Header(Group),
    /// `actions[index]`, shown with `group`'s icon.
    Action {
        index: usize,
        group: Group,
    },
}

/// `toMenuItems`: with `headers` (`editor.codeActionWidget.showHeaders`), the actions by
/// group under their headers; without, in their order.
pub fn menu_items(actions: &[CodeAction], headers: bool) -> Vec<MenuItem> {
    if !headers {
        return (0..actions.len())
            .map(|index| MenuItem::Action {
                index,
                group: MORE_ACTIONS,
            })
            .collect();
    }
    let mut groups: Vec<(Group, Vec<usize>)> = GROUPS.iter().map(|g| (*g, Vec::new())).collect();
    for (index, action) in actions.iter().enumerate() {
        // An action without a kind (`HierarchicalKind.None`) only goes in the last group.
        let kind = action.kind.as_ref().map_or("@@none@@", |k| k.as_str());
        if let Some((_, members)) = groups.iter_mut().find(|(g, _)| kind_contains(g.kind, kind)) {
            members.push(index);
        }
    }
    let mut out = Vec::new();
    for (group, members) in groups {
        if members.is_empty() {
            continue;
        }
        out.push(MenuItem::Header(group));
        out.extend(
            members
                .into_iter()
                .map(|index| MenuItem::Action { index, group }),
        );
    }
    out
}

/// `_getRangeOfSelectionUnlessWhitespaceEnclosed` for an empty selection at char `column`
/// of `line` (`editor.lightbulb.enabled: onCode`): an empty line, a cursor before leading
/// whitespace, after trailing whitespace, or between two whitespace characters.
pub fn whitespace_enclosed(line: &str, column: usize) -> bool {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return true;
    }
    let column = column.min(chars.len());
    if column == 0 {
        chars[0].is_whitespace()
    } else if column == chars.len() {
        chars[chars.len() - 1].is_whitespace()
    } else {
        chars[column - 1].is_whitespace() && chars[column].is_whitespace()
    }
}

/// Where the light bulb goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightbulbSpot {
    /// On `line` (0-based) at char `column`.
    Line {
        line: usize,
        column: usize,
    },
    /// In the gutter, on the cursor's line.
    Gutter,
    Hidden,
}

/// `computeIndentLevel`: the visible columns of `line`'s indentation; `None` for a line of
/// only whitespace.
fn indent_level(line: &str, tab_size: usize) -> Option<usize> {
    let mut columns = 0;
    for c in line.chars() {
        match c {
            ' ' => columns += 1,
            '\t' => columns = columns - columns % tab_size.max(1) + tab_size.max(1),
            _ => return Some(columns),
        }
    }
    None
}

/// `LightbulbWidget.update`: over the cursor line's indentation when it is wider than 22px,
/// else on a free line above or below (blank, indented, or of at most one character),
/// else in the gutter. `line(i)` is line `i`'s text; `column` is the cursor's char column.
pub fn lightbulb_spot(
    line_count: usize,
    line: impl Fn(usize) -> String,
    cursor_line: usize,
    column: usize,
    tab_size: usize,
    space_width: f32,
) -> LightbulbSpot {
    let text = line(cursor_line);
    let wide_indent =
        indent_level(&text, tab_size).is_some_and(|level| space_width * level as f32 > 22.0);
    if wide_indent {
        return LightbulbSpot::Line {
            line: cursor_line,
            column: 0,
        };
    }
    // VS Code's 1-based line numbers from here on.
    let c = cursor_line + 1;
    let free = |n: usize| {
        let t = line(n - 1);
        t.is_empty() || t.starts_with(char::is_whitespace) || t.chars().count() <= 1
    };
    let mut y = c;
    if c > 1 {
        let last = c == line_count;
        let above = free(c - 1);
        let below = !last && free(c + 1);
        let here = free(c);
        let neither = !below && !above;
        if neither {
            return LightbulbSpot::Gutter;
        }
        if above || last {
            y -= 1;
        } else if below || (neither && here) {
            y += 1;
        }
    } else if c == line_count || (!free(c + 1) && !free(c)) {
        return LightbulbSpot::Gutter;
    } else if c < line_count {
        y += 1;
    } else if (column + 1) as f32 * space_width < 22.0 {
        return LightbulbSpot::Hidden;
    }
    let target = line(y - 1);
    let mut chars = target.chars();
    let one_char =
        chars.next().is_some_and(|c| !c.is_whitespace()) && chars.all(char::is_whitespace);
    LightbulbSpot::Line {
        line: y - 1,
        column: usize::from(one_char),
    }
}
