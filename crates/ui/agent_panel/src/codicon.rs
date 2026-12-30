//! The codicons the chat view draws, by VS Code's names and 1.139.1 codepoints. Rendered with
//! the bundled font ([`nv_icons::FONT_FAMILY`]).
use gpui::{Div, Hsla, ParentElement, Pixels, SharedString, Styled, div};

macro_rules! codicons {
    ($($name:ident = $id:literal, $cp:literal;)*) => {
        $(pub const $name: char = match char::from_u32($cp) {
            Some(c) => c,
            None => '\u{FFFD}',
        };)*
        /// Every glyph above: (codicon id, char).
        pub const ALL: &[(&str, char)] = &[$(($id, $name)),*];
    };
}

codicons! {
    ADD = "add", 0xEA60;
    AGENT = "agent", 0xEC67;
    ARROW_DOWN = "arrow-down", 0xEA9A;
    ARROW_LEFT = "arrow-left", 0xEA9B;
    ARROW_SWAP = "arrow-swap", 0xEBCB;
    ARROW_UP = "arrow-up", 0xEAA1;
    ARROW_UP_COMPACT = "arrow-up-compact", 0xECEB;
    ATTACH = "attach", 0xEC34;
    CHAT_SPARKLE = "chat-sparkle", 0xEC4F;
    CHECK = "check", 0xEAB2;
    CHECK_ALL = "check-all", 0xEBB1;
    CHECKLIST = "checklist", 0xEAB3;
    CHEVRON_DOWN = "chevron-down", 0xEAB4;
    CHEVRON_RIGHT = "chevron-right", 0xEAB6;
    CHEVRON_UP = "chevron-up", 0xEAB7;
    CIRCLE_LARGE_FILLED = "circle-large-filled", 0xEBB4;
    CIRCLE_LARGE_OUTLINE = "circle-large-outline", 0xEBB5;
    CIRCLE_OUTLINE = "circle-outline", 0xEABC;
    CIRCLE_SLASH = "circle-slash", 0xEABD;
    CLEAR_ALL = "clear-all", 0xEABF;
    CLOSE = "close", 0xEA76;
    COPY = "copy", 0xEBCC;
    DEBUG_STOP = "debug-stop", 0xEAD7;
    DISCARD = "discard", 0xEAE2;
    EDIT = "edit", 0xEA73;
    ELLIPSIS = "ellipsis", 0xEA7C;
    ERROR = "error", 0xEA87;
    EYE = "eye", 0xEA70;
    FILE = "file", 0xEA7B;
    FILE_CODE = "file-code", 0xEAE9;
    FILE_MEDIA = "file-media", 0xEAEA;
    FOLDER = "folder", 0xEA83;
    FOLDER_OPENED = "folder-opened", 0xEAF7;
    GIT_COMPARE = "git-compare", 0xEAFD;
    GIT_MERGE = "git-merge", 0xEAFE;
    GLOBE = "globe", 0xEB01;
    GO_TO_FILE = "go-to-file", 0xEA94;
    HISTORY = "history", 0xEA82;
    INFO = "info", 0xEA74;
    KEBAB_VERTICAL = "kebab-vertical", 0xEB10;
    LAYOUT_SIDEBAR_LEFT = "layout-sidebar-left", 0xEBF3;
    LAYOUT_SIDEBAR_RIGHT = "layout-sidebar-right", 0xEBF4;
    LIGHTBULB = "lightbulb", 0xEA61;
    LOADING = "loading", 0xEB19;
    MENTION = "mention", 0xEB1F;
    NEW_SESSION = "new-session", 0xEC84;
    PASS = "pass", 0xEBA4;
    PASS_FILLED = "pass-filled", 0xEBB3;
    RECORD = "record", 0xEBA7;
    REFRESH = "refresh", 0xEB37;
    ROBOT = "robot", 0xEC20;
    SEARCH = "search", 0xEA6D;
    SEND = "send", 0xEC0F;
    SETTINGS_GEAR = "settings-gear", 0xEB51;
    SKIP = "skip", 0xEC6A;
    SPARKLE = "sparkle", 0xEC10;
    STOP_CIRCLE = "stop-circle", 0xEBA5;
    TERMINAL = "terminal", 0xEA85;
    TOOLS = "tools", 0xEB6D;
    TRASH = "trash", 0xEA81;
    WARNING = "warning", 0xEA6C;
}

/// The glyph for a codicon id as `nv_chat` names them (`"pass-filled"`); `None` if unknown.
pub fn by_name(id: &str) -> Option<char> {
    ALL.iter().find(|(n, _)| *n == id).map(|(_, c)| *c)
}

/// A `size` square showing `glyph`, centered (VS Code draws chat codicons at 16 px).
pub fn glyph(glyph: char, size: Pixels, color: Hsla) -> Div {
    div()
        .flex_none()
        .size(size)
        .flex()
        .items_center()
        .justify_center()
        .font_family(nv_icons::FONT_FAMILY)
        .text_size(size)
        .line_height(size)
        .text_color(color)
        .child(SharedString::from(glyph.to_string()))
}
