//! `terminal.integrated.*`, typed with VS Code's defaults, validation and clamps
//! (`terminalConfiguration.ts`, `TerminalConfigurationService.getFont`).
use crate::typed::Reader;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalCursorStyle {
    Block,
    Line,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InactiveCursorStyle {
    Outline,
    Block,
    Line,
    Underline,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectLocale {
    Auto,
    Off,
    On,
}

/// `terminal.integrated.enableMultiLinePasteWarning`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MultiLinePasteWarning {
    /// Warn, except where the shell takes a multi-line paste natively (bracketed paste).
    Auto,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitCwd {
    WorkspaceRoot,
    Initial,
    Inherited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsHideCondition {
    Never,
    SingleTerminal,
    SingleGroup,
}

/// One `terminal.integrated.profiles.osx` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalProfileSetting {
    /// The shell, or fallbacks tried in order.
    pub path: Vec<String>,
    pub args: Vec<String>,
    /// Variables to set (`None`: remove).
    pub env: Vec<(String, Option<String>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalSettings {
    /// Empty: the editor's font family.
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
    /// CSS weights: `normal` is 400, `bold` 700.
    pub font_weight: u16,
    pub font_weight_bold: u16,
    pub cursor_style: TerminalCursorStyle,
    pub cursor_style_inactive: InactiveCursorStyle,
    pub cursor_blinking: bool,
    pub cursor_width: f32,
    pub scrollback: usize,
    /// `terminal.integrated.defaultProfile.osx`.
    pub default_profile: Option<String>,
    /// `terminal.integrated.profiles.osx` by name; `None` where a layer set it to `null`.
    pub profiles: Vec<(String, Option<TerminalProfileSetting>)>,
    pub cwd: Option<String>,
    /// `terminal.integrated.env.osx` (`None`: remove the variable).
    pub env: Vec<(String, Option<String>)>,
    pub detect_locale: DetectLocale,
    pub word_separators: String,
    pub copy_on_selection: bool,
    pub mac_option_is_meta: bool,
    pub minimum_contrast_ratio: f32,
    pub draw_bold_text_in_bright_colors: bool,
    pub mouse_wheel_scroll_sensitivity: f32,
    pub fast_scroll_sensitivity: f32,
    pub allow_chords: bool,
    pub send_keybindings_to_shell: bool,
    /// Extra command ids (and `-id` removals) for VS Code's skip-shell list.
    pub commands_to_skip_shell: Vec<String>,
    pub split_cwd: SplitCwd,
    pub show_exit_alert: bool,
    pub tabs_enabled: bool,
    pub tabs_hide_condition: TabsHideCondition,
    /// `terminal.integrated.tabs.location` is `left` (default `right`).
    pub tabs_location_left: bool,
    pub ignore_bracketed_paste_mode: bool,
    /// `terminal.integrated.fontLigatures.enabled`.
    pub font_ligatures: bool,
    pub hide_on_last_closed: bool,
    /// `terminal.integrated.allowedLinkSchemes`: the URI schemes a terminal link opens
    /// without asking.
    pub allowed_link_schemes: Vec<String>,
    pub enable_multi_line_paste_warning: MultiLinePasteWarning,
}

impl TerminalSettings {
    /// The profile called `name`, unless it was removed.
    pub fn profile(&self, name: &str) -> Option<&TerminalProfileSetting> {
        self.profiles
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, p)| p.as_ref())
    }
}

/// VS Code 1.139.1's `terminal.integrated.*` defaults on macOS.
pub(crate) fn defaults() -> Value {
    serde_json::json!({
        "terminal.integrated.fontFamily": "",
        "terminal.integrated.fontSize": 12,
        "terminal.integrated.lineHeight": 1,
        "terminal.integrated.letterSpacing": 0,
        "terminal.integrated.fontWeight": "normal",
        "terminal.integrated.fontWeightBold": "bold",
        "terminal.integrated.cursorStyle": "block",
        "terminal.integrated.cursorStyleInactive": "outline",
        "terminal.integrated.cursorBlinking": false,
        "terminal.integrated.cursorWidth": 1,
        "terminal.integrated.scrollback": 1000,
        "terminal.integrated.defaultProfile.osx": null,
        "terminal.integrated.profiles.osx": default_profiles(),
        "terminal.integrated.cwd": "",
        "terminal.integrated.env.osx": {},
        "terminal.integrated.detectLocale": "auto",
        "terminal.integrated.wordSeparators": " ()[]{}',\"`\u{2500}\u{2018}\u{2019}\u{201C}\u{201D}|",
        "terminal.integrated.copyOnSelection": false,
        "terminal.integrated.macOptionIsMeta": false,
        "terminal.integrated.minimumContrastRatio": 4.5,
        "terminal.integrated.drawBoldTextInBrightColors": true,
        "terminal.integrated.mouseWheelScrollSensitivity": 1,
        "terminal.integrated.fastScrollSensitivity": 5,
        "terminal.integrated.allowChords": true,
        "terminal.integrated.sendKeybindingsToShell": false,
        "terminal.integrated.commandsToSkipShell": [],
        "terminal.integrated.splitCwd": "inherited",
        "terminal.integrated.showExitAlert": true,
        "terminal.integrated.tabs.enabled": true,
        "terminal.integrated.tabs.hideCondition": "singleTerminal",
        "terminal.integrated.tabs.location": "right",
        "terminal.integrated.ignoreBracketedPasteMode": false,
        "terminal.integrated.fontLigatures.enabled": false,
        "terminal.integrated.hideOnLastClosed": true,
        "terminal.integrated.allowedLinkSchemes": ["file", "http", "https", "mailto", "vscode", "vscode-insiders"],
        "terminal.integrated.enableMultiLinePasteWarning": "auto"
    })
}

/// VS Code's `terminal.integrated.profiles.osx` default.
fn default_profiles() -> Value {
    serde_json::json!({
        "bash": { "path": "bash", "args": ["-l"], "icon": "terminal-bash" },
        "zsh": { "path": "zsh", "args": ["-l"] },
        "fish": { "path": "fish", "args": ["-l"] },
        "tmux": { "path": "tmux", "icon": "terminal-tmux" },
        "pwsh": { "path": "pwsh", "icon": "terminal-powershell" }
    })
}

/// A string, or each string of an array (profile `path` and `args`).
fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// An environment object: strings set, `null` removes; other values are skipped.
fn env_entries(v: Option<&Value>) -> Vec<(String, Option<String>)> {
    let Some(Value::Object(obj)) = v else {
        return Vec::new();
    };
    let mut out: Vec<(String, Option<String>)> = obj
        .iter()
        .filter_map(|(k, v)| match v {
            Value::String(s) => Some((k.clone(), Some(s.clone()))),
            Value::Null => Some((k.clone(), None)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// VS Code `_normalizeFontWeight`: `normal`/`bold`, or a number clamped to 1..=1000.
fn font_weight(v: &Value) -> Option<u16> {
    match v {
        Value::String(s) if s == "normal" => Some(400),
        Value::String(s) if s == "bold" => Some(700),
        Value::String(s) => s.parse::<f64>().ok().map(|n| n.clamp(1.0, 1000.0) as u16),
        Value::Number(n) => n.as_f64().map(|n| n.clamp(1.0, 1000.0) as u16),
        _ => None,
    }
}

pub(crate) fn read(r: &mut Reader) -> TerminalSettings {
    const P: &str = "terminal.integrated.";
    let key = |k: &str| format!("{P}{k}");
    let profiles = match r.raw(&key("profiles.osx")) {
        Some(Value::Object(obj)) => {
            let mut out: Vec<(String, Option<TerminalProfileSetting>)> = obj
                .iter()
                .map(|(name, v)| {
                    let p = v.as_object().map(|o| TerminalProfileSetting {
                        path: strings(o.get("path")),
                        args: strings(o.get("args")),
                        env: env_entries(o.get("env")),
                    });
                    (name.clone(), p.filter(|p| !p.path.is_empty()))
                })
                .collect();
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        }
        _ => Vec::new(),
    };
    TerminalSettings {
        font_family: r.string(&key("fontFamily")),
        font_size: (r.num(&key("fontSize")) as f32).clamp(6.0, 100.0),
        line_height: (r.num(&key("lineHeight")) as f32).max(1.0),
        letter_spacing: (r.num(&key("letterSpacing")).floor() as f32).max(-5.0),
        font_weight: r.get(&key("fontWeight"), font_weight),
        font_weight_bold: r.get(&key("fontWeightBold"), font_weight),
        cursor_style: r.one_of(
            &key("cursorStyle"),
            &[
                ("block", TerminalCursorStyle::Block),
                ("line", TerminalCursorStyle::Line),
                ("underline", TerminalCursorStyle::Underline),
            ],
        ),
        cursor_style_inactive: r.one_of(
            &key("cursorStyleInactive"),
            &[
                ("outline", InactiveCursorStyle::Outline),
                ("block", InactiveCursorStyle::Block),
                ("line", InactiveCursorStyle::Line),
                ("underline", InactiveCursorStyle::Underline),
                ("none", InactiveCursorStyle::None),
            ],
        ),
        cursor_blinking: r.bool(&key("cursorBlinking")),
        cursor_width: r.num(&key("cursorWidth")).max(1.0) as f32,
        scrollback: r.num(&key("scrollback")).max(0.0) as usize,
        default_profile: match r.raw(&key("defaultProfile.osx")) {
            Some(Value::String(s)) if !s.is_empty() => Some(s),
            _ => None,
        },
        profiles,
        cwd: Some(r.string(&key("cwd"))).filter(|c| !c.is_empty()),
        env: env_entries(r.raw(&key("env.osx")).as_ref()),
        detect_locale: r.one_of(
            &key("detectLocale"),
            &[
                ("auto", DetectLocale::Auto),
                ("off", DetectLocale::Off),
                ("on", DetectLocale::On),
            ],
        ),
        word_separators: r.string(&key("wordSeparators")),
        copy_on_selection: r.bool(&key("copyOnSelection")),
        mac_option_is_meta: r.bool(&key("macOptionIsMeta")),
        minimum_contrast_ratio: r.num(&key("minimumContrastRatio")) as f32,
        draw_bold_text_in_bright_colors: r.bool(&key("drawBoldTextInBrightColors")),
        mouse_wheel_scroll_sensitivity: r.num(&key("mouseWheelScrollSensitivity")) as f32,
        fast_scroll_sensitivity: r.num(&key("fastScrollSensitivity")) as f32,
        allow_chords: r.bool(&key("allowChords")),
        send_keybindings_to_shell: r.bool(&key("sendKeybindingsToShell")),
        commands_to_skip_shell: r.get(&key("commandsToSkipShell"), |v| {
            v.as_array().map(|_| strings(Some(v)))
        }),
        split_cwd: r.one_of(
            &key("splitCwd"),
            &[
                ("workspaceRoot", SplitCwd::WorkspaceRoot),
                ("initial", SplitCwd::Initial),
                ("inherited", SplitCwd::Inherited),
            ],
        ),
        show_exit_alert: r.bool(&key("showExitAlert")),
        tabs_enabled: r.bool(&key("tabs.enabled")),
        tabs_hide_condition: r.one_of(
            &key("tabs.hideCondition"),
            &[
                ("never", TabsHideCondition::Never),
                ("singleTerminal", TabsHideCondition::SingleTerminal),
                ("singleGroup", TabsHideCondition::SingleGroup),
            ],
        ),
        tabs_location_left: r.one_of(&key("tabs.location"), &[("left", true), ("right", false)]),
        ignore_bracketed_paste_mode: r.bool(&key("ignoreBracketedPasteMode")),
        font_ligatures: r.bool(&key("fontLigatures.enabled")),
        hide_on_last_closed: r.bool(&key("hideOnLastClosed")),
        allowed_link_schemes: r.get(&key("allowedLinkSchemes"), |v| {
            v.as_array().map(|_| strings(Some(v)))
        }),
        // A boolean was this setting before it had modes: `true` is `auto`, `false` `never`.
        enable_multi_line_paste_warning: r.get(&key("enableMultiLinePasteWarning"), |v| match v {
            Value::Bool(true) => Some(MultiLinePasteWarning::Auto),
            Value::Bool(false) => Some(MultiLinePasteWarning::Never),
            Value::String(s) => match s.as_str() {
                "auto" => Some(MultiLinePasteWarning::Auto),
                "always" => Some(MultiLinePasteWarning::Always),
                "never" => Some(MultiLinePasteWarning::Never),
                _ => None,
            },
            _ => None,
        }),
    }
}
