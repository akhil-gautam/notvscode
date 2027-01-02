//! VS Code's Codicons, bundled as a font. [`Icon`] names the glyphs the workbench uses; the
//! codepoints are the ones VS Code 1.139.1 registers (`codiconsLibrary`).
use gpui::{
    Animation, AnimationExt, App, Bounds, Div, ElementId, Hsla, ParentElement, Pixels, Radians,
    SharedString, Styled, TransformationMatrix, Window, canvas, div, percentage,
};
use std::{borrow::Cow, time::Duration};

/// The font family name inside `codicon.ttf`.
pub const FONT_FAMILY: &str = "codicon";

/// The bundled font: Codicons with an empty `m` glyph added so gpui loads it
/// (`tools/patch-codicon.py`; CC-BY-4.0, see `assets/fonts/NOTICE.md`).
pub const FONT: &[u8] = include_bytes!("../../../../assets/fonts/codicon.ttf");

/// The font's attribution for users (CC-BY-4.0 §3(a)(1)): creator, licence and its link, the
/// warranty disclaimer, and the modification. `assets/fonts/NOTICE.md` has the full notice.
pub const NOTICE: &str = "Codicons font © Microsoft Corporation \
(https://github.com/microsoft/vscode-codicons), licensed under CC-BY-4.0 \
(https://creativecommons.org/licenses/by/4.0/) and provided as is, without warranties. \
This copy is modified: an empty \"m\" glyph is added. The turning sync icon is that \
font's sync glyph drawn as an SVG, under the same terms.";

macro_rules! icons {
    ($($variant:ident = $name:literal, $cp:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant),* }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),*];

            /// The codicon id (`codicon-files` → `"files"`).
            pub fn name(self) -> &'static str {
                match self { $(Icon::$variant => $name),* }
            }

            pub fn codepoint(self) -> u32 {
                match self { $(Icon::$variant => $cp),* }
            }
        }
    };
}

icons! {
    Files = "files", 0xEAF0;
    SearchLarge = "search-large", 0xEC70;
    SourceControl = "source-control", 0xEA68;
    RunAndDebug = "debug-alt", 0xEB91;
    Extensions = "extensions", 0xEAE6;
    Agent = "agent", 0xEC67;
    Account = "account", 0xEB99;
    SettingsGear = "settings-gear", 0xEB51;
    RecordKeys = "record-keys", 0xEA65; // the same glyph as `keyboard` (60005)
    SortPrecedence = "sort-precedence", 0xEB55;
    ColorMode = "color-mode", 0xEAC6; // 60102: the Color Theme picker's title button
    Close = "close", 0xEA76;
    CircleFilled = "circle-filled", 0xEA71;
    CircleSmallFilled = "circle-small-filled", 0xEB8A;
    ArrowLeft = "arrow-left", 0xEA9B;
    ArrowRight = "arrow-right", 0xEA9C;
    Layout = "layout", 0xEBEB;
    LayoutSidebarLeft = "layout-sidebar-left", 0xEBF3;
    LayoutSidebarLeftOff = "layout-sidebar-left-off", 0xEC02;
    LayoutPanel = "layout-panel", 0xEBF2;
    LayoutPanelOff = "layout-panel-off", 0xEC01;
    LayoutSidebarRight = "layout-sidebar-right", 0xEBF4;
    LayoutSidebarRightOff = "layout-sidebar-right-off", 0xEC00;
    ScreenFull = "screen-full", 0xEB4C;
    ScreenNormal = "screen-normal", 0xEB4D;
    SaveAll = "save-all", 0xEB49;
    EditorLayout = "editor-layout", 0xEAE3;
    SplitHorizontal = "split-horizontal", 0xEB56;
    Preview = "preview", 0xEB2F;
    OpenPreview = "open-preview", 0xEB28;
    FileCode = "file-code", 0xEAE9;
    FileMedia = "file-media", 0xEAEA;
    Copy = "copy", 0xEBCC;
    Sparkle = "sparkle", 0xEC10;
    DebugStop = "debug-stop", 0xEAD7;
    SplitVertical = "split-vertical", 0xEB57;
    Ellipsis = "ellipsis", 0xEA7C;
    ChevronRight = "chevron-right", 0xEAB6;
    ChevronDown = "chevron-down", 0xEAB4;
    Remote = "remote", 0xEB3A;
    Shield = "shield", 0xEB53;
    Check = "check", 0xEAB2;
    Pin = "pin", 0xEB2B;
    CircleOutline = "circle-outline", 0xEABC;
    Pinned = "pinned", 0xEBA0;
    PinnedDirty = "pinned-dirty", 0xEBB2;
    LockSmall = "lock-small", 0xEBE7;
    Error = "error", 0xEA87;
    Warning = "warning", 0xEA6C;
    Bell = "bell", 0xEAA2;
    BellDot = "bell-dot", 0xEB9A;
    BellSlash = "bell-slash", 0xEC08;
    BellSlashDot = "bell-slash-dot", 0xEC09;
    SymbolFile = "symbol-file", 0xEB60;
    SymbolModule = "symbol-module", 0xEA8B;
    SymbolClass = "symbol-class", 0xEB5B;
    SymbolProperty = "symbol-property", 0xEB65;
    SymbolField = "symbol-field", 0xEB5F;
    SymbolEnum = "symbol-enum", 0xEA95;
    SymbolInterface = "symbol-interface", 0xEB61;
    SymbolFunction = "symbol-function", 0xEA8C;
    SymbolVariable = "symbol-variable", 0xEA88;
    SymbolConstant = "symbol-constant", 0xEB5D;
    SymbolString = "symbol-string", 0xEB8D;
    SymbolNumber = "symbol-number", 0xEA90;
    SymbolBoolean = "symbol-boolean", 0xEA8F;
    SymbolArray = "symbol-array", 0xEA8A;
    SymbolKey = "symbol-key", 0xEA93;
    SymbolEnumMember = "symbol-enum-member", 0xEB5E;
    SymbolStruct = "symbol-struct", 0xEA91;
    SymbolEvent = "symbol-event", 0xEA86;
    SymbolOperator = "symbol-operator", 0xEB64;
    SymbolTypeParameter = "symbol-type-parameter", 0xEA92;
    Info = "info", 0xEA74;
    NewFile = "new-file", 0xEA7F;
    NewFolder = "new-folder", 0xEA80;
    Refresh = "refresh", 0xEB37;
    CollapseAll = "collapse-all", 0xEAC5;
    CaseSensitive = "case-sensitive", 0xEAB1;
    WholeWord = "whole-word", 0xEB7E;
    Regex = "regex", 0xEB38;
    PreserveCase = "preserve-case", 0xEB2E;
    ArrowUp = "arrow-up", 0xEAA1;
    ArrowDown = "arrow-down", 0xEA9A;
    Selection = "selection", 0xEB85;
    Replace = "replace", 0xEB3D;
    ReplaceAll = "replace-all", 0xEB3C;
    ChevronUp = "chevron-up", 0xEAB7;
    ChevronLeft = "chevron-left", 0xEAB5;
    ClearAll = "clear-all", 0xEABF;
    Filter = "filter", 0xEAF1;
    ListFilter = "list-filter", 0xEB83;
    SearchFuzzy = "search-fuzzy", 0xEC0D;
    ListTree = "list-tree", 0xEB86;
    ListFlat = "list-flat", 0xEB84;
    LightBulb = "light-bulb", 0xEA61;
    LightbulbAutofix = "lightbulb-autofix", 0xEB13;
    SurroundWith = "surround-with", 0xEC24;
    ExpandAll = "expand-all", 0xEB95;
    Folder = "folder", 0xEA83;
    File = "file", 0xEA7B;
    Trash = "trash", 0xEA81;
    Edit = "edit", 0xEA73;
    FolderOpened = "folder-opened", 0xEAF7;
    KebabVertical = "kebab-vertical", 0xEB10;
    CloseAll = "close-all", 0xEAC1;
    SymbolMisc = "symbol-misc", 0xEB63;
    Exclude = "exclude", 0xEAE5;
    Book = "book", 0xEAA4;
    GoToFile = "go-to-file", 0xEA94;
    Add = "add", 0xEA60;
    Terminal = "terminal", 0xEA85;
    GitBranch = "git-branch", 0xEC6F;
    GitBranchChanges = "git-branch-changes", 0xEC6C;
    GitBranchStagedChanges = "git-branch-staged-changes", 0xEC6D;
    GitBranchConflicts = "git-branch-conflicts", 0xEC6E;
    GitCommit = "git-commit", 0xEAFC;
    Tag = "tag", 0xEA66;
    Discard = "discard", 0xEAE2;
    Remove = "remove", 0xEB3B;
    Cloud = "cloud", 0xEBAA;
    CloudDownload = "cloud-download", 0xEAC2;
    StarFull = "star-full", 0xEB59;
    VerifiedFilled = "verified-filled", 0xEBE9;
    CloudUpload = "cloud-upload", 0xEAC3;
    Lock = "lock", 0xEA75;
    Unlock = "unlock", 0xEB74;
    Sync = "sync", 0xEA77;
    DebugDisconnect = "debug-disconnect", 0xEAD0;
    References = "references", 0xEB36;
    SymbolUnit = "symbol-unit", 0xEA96;
    SymbolKeyword = "symbol-keyword", 0xEB62;
    SymbolSnippet = "symbol-snippet", 0xEB66;
    SymbolColor = "symbol-color", 0xEB5C;
}

impl Icon {
    /// The icon whose codicon id is `name` (`"symbol-function"`), if it is bundled here.
    pub fn by_name(name: &str) -> Option<Icon> {
        // Codicon ids that share a glyph with another id (`codiconsLibrary` aliases).
        let name = match name {
            "symbol-namespace" | "symbol-package" | "symbol-object" => "symbol-module",
            "symbol-method" | "symbol-constructor" => "symbol-function",
            "symbol-null" => "symbol-boolean",
            "symbol-value" => "symbol-enum",
            "symbol-text" => "symbol-key",
            "symbol-reference" => "go-to-file",
            "symbol-folder" => "folder",
            "symbol-customcolor" => "symbol-color",
            "symbol-ruler" => "symbol-unit",
            n => n,
        };
        Icon::ALL.iter().copied().find(|i| i.name() == name)
    }

    pub fn glyph(self) -> char {
        char::from_u32(self.codepoint()).unwrap_or('\u{FFFD}')
    }
}

/// Makes [`FONT_FAMILY`] available to text rendering. Call once at startup.
pub fn register(cx: &mut App) -> anyhow::Result<()> {
    cx.text_system().add_fonts(vec![Cow::Borrowed(FONT)])
}

/// A square element showing `icon` at `size` (VS Code draws codicons at 16 px in lists and
/// tabs, 24 px in the activity bar).
pub fn icon(icon: Icon, size: Pixels, color: impl Into<Hsla>) -> Div {
    div()
        .flex_none()
        .size(size)
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_FAMILY)
        .text_size(size)
        .line_height(size)
        .text_color(color.into())
        .child(SharedString::from(icon.glyph().to_string()))
}

/// `codicon-sync` as an SVG drawn from its outline in the upstream font
/// (`python3 tools/codicon-svg.py sync 0xEA77`): a glyph cannot turn, an SVG can.
const SYNC_SVG: &[u8] = include_bytes!("../../../../assets/fonts/codicon-sync.svg");
/// The key the window's sprite atlas keeps the drawn SVG under: a static name, so a frame
/// neither hashes nor copies the SVG nor formats a key (gpui's `svg().data()` does all three).
const SYNC_SVG_KEY: &str = "nv-icons/codicon-sync.svg";

/// `@keyframes codicon-spin` takes 1.5 s a turn ...
pub const SPIN_PERIOD: Duration = Duration::from_millis(1500);
/// ... in 30 steps (`animation: codicon-spin 1.5s steps(30) infinite`, VS Code 1.143.0
/// workbench CSS offset 67724).
pub const SPIN_STEPS: f32 = 30.;

/// The turn `steps(30)` gives at `t` of the period: the last step reached (`jump-end`).
pub fn spin_turn(t: f32) -> f32 {
    (t * SPIN_STEPS).floor() / SPIN_STEPS
}

/// `$(icon~spin)` (`.codicon-modifier-spin`): `icon` at `size`, turning, when it is one the
/// codicons CSS turns and there is an outline for it (`sync`, the one the workbench spins);
/// `None` otherwise (draw it still with [`icon`]). It asks for a frame only per step (20 a
/// second), and only while it is drawn.
pub fn spinning_icon(
    icon: Icon,
    size: Pixels,
    color: impl Into<Hsla>,
    id: impl Into<ElementId>,
) -> Option<Div> {
    let (data, key) = match icon {
        Icon::Sync => (SYNC_SVG, SYNC_SVG_KEY),
        _ => return None,
    };
    let color = color.into();
    let turning = div().size(size).with_animation(
        id,
        Animation::new(SPIN_PERIOD)
            .repeat()
            .with_easing(spin_turn)
            .with_max_fps(SPIN_STEPS / SPIN_PERIOD.as_secs_f32()),
        move |frame, turn| {
            SPIN_DRAWN.with(|s| s.set(Some(turn)));
            let angle: Radians = percentage(turn).into();
            frame.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        paint_turned(bounds, data, key, angle, color, window, cx)
                    },
                )
                .size_full(),
            )
        },
    );
    Some(div().flex_none().size(size).child(turning))
}

/// The SVG `data`, kept in the atlas under `key`, in `bounds`, turned by `angle` about its
/// centre (what `svg().with_transformation(Transformation::rotate(..))` paints).
fn paint_turned(
    bounds: Bounds<Pixels>,
    data: &'static [u8],
    key: &'static str,
    angle: Radians,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = window.scale_factor();
    let center = bounds.center();
    let matrix = TransformationMatrix::unit()
        .translate(center.scale(scale))
        .rotate(angle)
        .translate(center.scale(-scale));
    // A failed draw (an atlas that is full) leaves the icon out of this frame only.
    window
        .paint_svg(
            bounds,
            SharedString::new_static(key),
            Some(data),
            matrix,
            color,
            cx,
        )
        .ok();
}

thread_local! {
    /// The turn (0 to 1) the last spinning icon drawn on this thread was given.
    static SPIN_DRAWN: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// The turn the last spinning icon drawn on this thread was given, and forget it: `None` when
/// none was drawn since the last call. For tests.
#[doc(hidden)]
pub fn take_spin_for_test() -> Option<f32> {
    SPIN_DRAWN.with(|s| s.take())
}

/// Every codicon the font has, by name: `name<TAB>codepoint`, sorted by name. The names are
/// VS Code's (`codiconsLibrary`), aliases included.
const CODICONS: &str = include_str!("codicons.tsv");

/// The glyph of codicon `name`, for names that come from elsewhere (an extension's icons); the
/// app's own are [`Icon`]s.
pub fn codicon(name: &str) -> Option<char> {
    static ALL: std::sync::OnceLock<Vec<(&str, char)>> = std::sync::OnceLock::new();
    let all = ALL.get_or_init(|| {
        let line = |l: &'static str| {
            let (name, code) = l.split_once('\t')?;
            Some((name, char::from_u32(u32::from_str_radix(code, 16).ok()?)?))
        };
        CODICONS.lines().filter_map(line).collect()
    });
    let at = all.binary_search_by(|(n, _)| (*n).cmp(name)).ok()?;
    Some(all[at].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codicons_are_found_by_name_and_alias() {
        assert!(CODICONS.lines().is_sorted_by_key(|l| l.split('\t').next()));
        assert_eq!(codicon("add"), codicon("plus"));
        assert_eq!(codicon("add"), char::from_u32(Icon::Add.codepoint()));
        assert!(codicon("server-process").is_some() && codicon("database").is_some());
        assert_eq!(codicon("no-such-icon"), None);
    }
}
