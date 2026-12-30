//! Theme packs: notvscode's own themes, each a day and a night palette of [`FIELDS`] colors
//! from which every workbench and code color is derived ([`theme_json`]).
//!
//! A user's pack is a JSON file of the same palettes ([`template`] writes one to start from):
//!
//! ```jsonc
//! { "name": "My Theme", "about": "…", "day": { "background": "#…", … }, "night": { … } }
//! ```
//!
//! `extra` inside `day` or `night` sets any VS Code color id over the derived one.
use crate::{Rgba, Theme, ThemeError, ThemeKind};
use serde_json::{Map, Value, json};

/// The half of a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Variant {
    Day,
    Night,
}

impl Variant {
    pub const BOTH: [Variant; 2] = [Variant::Day, Variant::Night];

    /// What the pack's name is followed by in the theme's.
    pub fn label(self) -> &'static str {
        match self {
            Variant::Day => "Day",
            Variant::Night => "Night",
        }
    }

    /// Its key in a pack file.
    pub fn key(self) -> &'static str {
        match self {
            Variant::Day => "day",
            Variant::Night => "night",
        }
    }

    pub fn kind(self) -> ThemeKind {
        match self {
            Variant::Day => ThemeKind::Light,
            Variant::Night => ThemeKind::Dark,
        }
    }
}

macro_rules! palette {
    ($($field:ident $name:literal: $help:literal,)*) => {
        /// The colors a pack is made of.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Palette {
            $(#[doc = $help] pub $field: Rgba,)*
        }

        /// The palette's color names, in the order files list them, and what each colors.
        pub const FIELDS: &[(&str, &str)] = &[$(($name, $help),)*];

        impl Palette {
            /// The colors in [`FIELDS`] order.
            pub fn colors(&self) -> [Rgba; FIELDS.len()] {
                [$(self.$field,)*]
            }

            fn from_colors(c: [Rgba; FIELDS.len()]) -> Palette {
                let [$($field,)*] = c;
                Palette { $($field,)* }
            }
        }
    };
}

palette! {
    background "background": "behind your code",
    sidebar "sidebar": "side bar, menus and pop-ups",
    frame "frame": "title bar and activity bar",
    statusbar "statusbar": "the strip along the bottom",
    text "text": "ordinary text",
    muted "muted": "quieter text: hints, inactive tabs",
    accent "accent": "buttons, links, the cursor",
    selection "selection": "behind selected text",
    keyword "keyword": "if, let, return",
    string "string": "\"text in quotes\"",
    number "number": "42, true",
    function "function": "names of functions",
    ty "type": "names of types and classes",
    variable "variable": "names of variables",
    comment "comment": "// notes like this one",
    red "red": "errors, deleted lines",
    yellow "yellow": "warnings, changed files",
    green "green": "added lines, new files",
    blue "blue": "information",
    purple "purple": "the terminal's purple",
    cyan "cyan": "the terminal's cyan",
}

/// A pack notvscode ships.
pub struct Pack {
    pub name: &'static str,
    pub tagline: &'static str,
    /// The themes' ids (and labels): the name followed by `Day` and `Night`.
    ids: [&'static str; 2],
    colors: [&'static str; 2],
}

macro_rules! pack {
    ($name:literal, $tagline:literal, $day:literal, $night:literal $(,)?) => {
        Pack {
            name: $name,
            tagline: $tagline,
            ids: [concat!($name, " Day"), concat!($name, " Night")],
            colors: [$day, $night],
        }
    };
}

/// The packs, in the gallery's order. The colors follow [`FIELDS`]; `tests/packs.rs` holds
/// each to its contrast.
pub const PACKS: &[Pack] = &[
    pack!(
        "Paperboy",
        "Fresh off the press. Ink, paper and one loud headline.",
        "#FAF6EC #EFE8D8 #E3D9C3 #1E1B18 #1E1B18 #5F574B #C0261C #F6DDA0 #B8241B #47691A #944F00 #1F5391 #6E3F9E #4A3F33 #706556 #BB251B #815A00 #47691A #1F5391 #8A3A86 #1C6B6B",
        "#1B1A18 #242220 #131211 #E8DFCB #EDE6D6 #A89F8D #FF7A66 #463E2E #FF8370 #B9D07E #F2B25C #8FC1F0 #CDA8EE #E3D2B4 #998F7F #FF7A66 #F2C35C #B9D07E #8FC1F0 #E39AD0 #86D0C8",
    ),
    pack!(
        "Mango Lassi",
        "Sweet, bright and a little bit spiced.",
        "#FFF9EA #FFF0CC #FFCB52 #C24A00 #3D2314 #75543C #AC4500 #FFDF8F #B43700 #446E10 #965000 #0F6E72 #9B2C6B #5E3A1E #816345 #BB2C1B #865800 #446E10 #1F6699 #9B2C6B #0F6E72",
        "#2A1912 #35211A #1D100B #FFB627 #FFEFD6 #C9A583 #FFB627 #5A391C #FF9448 #B8DE6F #FFD166 #7FE0CF #FF9EC4 #FFE0B0 #B18D6F #FF7F66 #FFD166 #B8DE6F #8CCBFF #FF9EC4 #7FE0CF",
    ),
    pack!(
        "Tidepool Disco",
        "Glowing things at the bottom of the sea, dancing.",
        "#F1FBF9 #DDF3EF #B5E4DC #0B6E6A #0D3138 #41676C #BD2954 #BDE4F2 #B82852 #096F53 #9A4D07 #0B6998 #6A45C2 #17505A #4D6D70 #B82C44 #7E5D00 #096F53 #0B6998 #8E3FB0 #096D78",
        "#06232C #0A2E39 #03171E #FF6F91 #DDF7F3 #86B3B4 #3FF0C8 #134852 #FF85A3 #6DF0B0 #FFC46B #5CD6FF #BDA4FF #B9F2EA #729FA3 #FF7F93 #FFD479 #6DF0B0 #5CD6FF #E29BFF #3FF0C8",
    ),
    pack!(
        "Insert Coin",
        "One more level. Then bed. Honest.",
        "#F8F9FF #E8EBFF #2A2C82 #D90036 #14153A #55587F #3B36D9 #D3D8FF #C50047 #007145 #A44500 #1557D6 #8A1FC0 #2E3170 #62658C #C7002D #805B00 #007145 #1557D6 #8A1FC0 #006B88",
        "#0A0A12 #14141F #000000 #FFE600 #F2F3FF #9A9CB8 #FFE600 #2D3062 #FF5C93 #45F596 #FF9F43 #4DD8FF #FFE34D #D5D7FF #8385A5 #FF5F6D #FFE34D #45F596 #6FA8FF #D68BFF #3DEFE0",
    ),
    pack!(
        "Treehouse",
        "Leaves overhead, snacks in the bucket, no adults.",
        "#F7F9EE #E6EDD3 #CFDDAE #3F6118 #22301A #536247 #3F7016 #CFE3A6 #8C4A12 #2E6F2F #8E3B6B #2A62A0 #1F6A6E #3B4F2A #5E6C51 #B0381D #7A5D00 #2E6F2F #2A62A0 #85408C #1F6A6E",
        "#131E16 #1B2A1F #0C150F #9BCB52 #E6F0DA #98AD90 #A9DC5C #31482B #E8AE6B #9BE08A #F7A8C6 #7FDCC0 #E9D66B #D6E6BE #83997D #FF8A70 #E9D66B #9BE08A #8AC4F0 #DBA6EC #7FDCC0",
    ),
    pack!(
        "Blueprint Cafe",
        "Big plans, drawn on a napkin, next to a flat white.",
        "#F3F7FD #E1EAF8 #1C4F9C #6B3F1D #12305C #475F83 #1C5CB8 #C6DAF7 #1C5CB8 #8A4B16 #A83E1C #0A6A80 #5C46B8 #274A7C #536888 #B5311E #825800 #2A6D3E #1C5CB8 #7A3FA8 #0A6A80",
        "#0F2D5C #133569 #0A2147 #F2DFC2 #F4F8FF #A9C2E6 #FFD596 #234E90 #FFD596 #C4E8A2 #FFA98A #8FE3FF #C9C0FF #D5E6FF #9DB6DA #FFA091 #FFD76B #9BE8B0 #9CCBFF #E3B5FF #8FE3FF",
    ),
    pack!(
        "Cherry Cola",
        "Fizzy, sticky and impossible to put down.",
        "#FFF6F6 #FFE5E8 #FFC4CC #A80F36 #3A1018 #7A4650 #B3123A #FFCAD2 #B3123A #3C6D26 #9F4800 #8A2F8F #6B4226 #5E1F2C #885A62 #C01A2C #855800 #3C6D26 #2B5FA6 #8A2F8F #166B75",
        "#230B11 #301119 #170509 #E8284F #FFE6E9 #CF9AA4 #FF7D96 #5A1C2C #FF7D96 #B7DB86 #FFB37A #F5A3FF #F0C5A0 #FFD0D6 #B4838C #FF7A7A #FFCC6E #B7DB86 #92C6FF #F5A3FF #84DEDD",
    ),
    pack!(
        "Moonbase Picnic",
        "Low gravity. Excellent sandwiches.",
        "#F6F6F7 #E8E9EC #D3D6DB #FF6B00 #1B1D22 #555A65 #A94300 #FFD8BD #A54100 #2B6B58 #8A5200 #2A5CA8 #5B4FA8 #3A3F4A #616670 #B52D1A #7D5A00 #2B6B58 #2A5CA8 #7E449E #196979",
        "#14161B #1E2127 #0B0C0F #FF6B00 #E9EBEF #9CA2AE #FF9345 #46341F #FF9345 #9ADBC5 #FFC57A #94BFFF #C3B8FF #D3D7DF #8B919E #FF8066 #FFC857 #9ADBC5 #94BFFF #DCA8F5 #84D8E8",
    ),
    pack!(
        "Grape Soda",
        "Purple is a flavour. Shake before opening.",
        "#FBF7FF #EFE3FF #D9BFFF #5F1A9E #2A1240 #664C80 #7A22C9 #E0CCFF #7A22C9 #476D00 #A83769 #2456C4 #A6440C #4A2A6B #755E8C #B9224C #7E5A00 #466B00 #2456C4 #9A2AA8 #0B6B72",
        "#1F1033 #2A1743 #150823 #B6FF3C #F3E9FF #B7A0D3 #C3FF57 #4B2A7A #DD9BFF #C3FF57 #FF9FC0 #8FC4FF #FFC27D #E2D0FF #A08ABD #FF85A0 #FFD769 #A8F26A #8FC4FF #F09BFF #7CEBE3",
    ),
    pack!(
        "Desert Drive-In",
        "Warm sand, a big sky and a double feature at dusk.",
        "#FBF2E8 #F4E1CC #17777C #B8400E #3B2A20 #6D5746 #0B6A72 #F5D3A2 #A93B0D #506818 #A0344A #0B6A72 #7E3F8F #5A4031 #766251 #AF301E #805700 #4E6618 #2A5F9E #8F3A80 #0B6870",
        "#1B1B3A #242449 #11112A #FF6B81 #FFEEDF #B4AACB #FFA468 #46396E #FF8FA0 #F7C873 #FFA468 #86D6E0 #C9AEFF #FFDCC2 #9C94BC #FF8088 #F7C873 #A5DE95 #92BBFF #F0A0E0 #86D6E0",
    ),
];

impl Pack {
    pub fn id(&self, variant: Variant) -> &'static str {
        self.ids[variant as usize]
    }

    pub fn palette(&self, variant: Variant) -> Palette {
        let mut colors = [Rgba::rgb(255, 0, 255); FIELDS.len()];
        for (slot, hex) in colors
            .iter_mut()
            .zip(self.colors[variant as usize].split(' '))
        {
            *slot = Rgba::parse(hex).unwrap_or(*slot);
        }
        Palette::from_colors(colors)
    }
}

/// The shipped pack and half whose theme id is `id`.
pub fn pack_of(id: &str) -> Option<(&'static Pack, Variant)> {
    PACKS.iter().find_map(|p| {
        Variant::BOTH
            .into_iter()
            .find(|v| p.id(*v) == id)
            .map(|v| (p, v))
    })
}

fn luminance(c: Rgba) -> f32 {
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

/// WCAG contrast of two opaque colors, 1 to 21.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `a` with `t` of `b` in it.
fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let at = |a: f32, b: f32| a + (b - a) * t;
    Rgba {
        r: at(a.r, b.r),
        g: at(a.g, b.g),
        b: at(a.b, b.b),
        a: 1.,
    }
}

fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// White or near-black, whichever reads better on `ground`.
pub fn ink_on(ground: Rgba) -> Rgba {
    let (white, black) = (Rgba::rgb(255, 255, 255), Rgba::rgb(10, 10, 10));
    if contrast(white, ground) >= contrast(black, ground) {
        white
    } else {
        black
    }
}

/// `ground` under the pointer: away from its ink, so the words on it get clearer.
fn lift(ground: Rgba) -> Rgba {
    let away = if ink_on(ground).r > 0.5 { 0 } else { 255 };
    mix(ground, Rgba::rgb(away, away, away), 0.14)
}

/// Every color of the workbench, from the palette.
fn workbench_colors(p: &Palette) -> Map<String, Value> {
    let mut out = Map::new();
    let mut set = |c: Rgba, keys: &str| {
        for key in keys.split_whitespace() {
            out.insert(key.to_string(), Value::String(c.to_hex()));
        }
    };
    let clear = alpha(p.background, 0.);
    let (bg, side, text, accent) = (p.background, p.sidebar, p.text, p.accent);
    let line = mix(bg, text, 0.14);
    let edge = mix(side, text, 0.24);
    let hover = mix(side, text, 0.07);
    let picked = mix(side, accent, 0.24);
    let on_accent = ink_on(accent);
    let on_status = ink_on(p.statusbar);
    // A frame may be a strong color of its own.
    let on_frame = if contrast(text, p.frame) >= 7. {
        text
    } else {
        ink_on(p.frame)
    };
    let quiet_frame = mix(on_frame, p.frame, 0.25);
    // The accent marks things on the frame where it shows there.
    let frame_mark = if contrast(accent, p.frame) >= 3. {
        accent
    } else {
        on_frame
    };

    set(
        text,
        "foreground editor.foreground sideBar.foreground sideBarTitle.foreground sideBarSectionHeader.foreground panelTitle.activeForeground tab.activeForeground tab.selectedForeground tab.unfocusedActiveForeground tab.hoverForeground modernTab.activeForeground editorWidget.foreground editorHoverWidget.foreground editorSuggestWidget.foreground editorSuggestWidget.selectedForeground quickInput.foreground quickInputList.focusForeground quickInputList.focusIconForeground input.foreground dropdown.foreground settings.dropdownForeground settings.textInputForeground settings.numberInputForeground checkbox.foreground settings.checkboxForeground menu.foreground menu.selectionForeground menubar.selectionForeground notifications.foreground notificationCenterHeader.foreground list.activeSelectionForeground list.activeSelectionIconForeground list.focusForeground list.inactiveSelectionForeground list.hoverForeground breadcrumb.focusForeground breadcrumb.activeSelectionForeground peekViewTitleLabel.foreground peekViewResult.fileForeground peekViewResult.selectionForeground terminal.foreground surface.foreground agentsPanel.foreground agentsChatInput.foreground agentsNewSessionButton.foreground inputOption.activeForeground inputValidation.errorForeground inputValidation.infoForeground inputValidation.warningForeground keybindingLabel.foreground settings.headerForeground button.secondaryForeground charts.foreground banner.foreground",
    );
    set(
        p.muted,
        "descriptionForeground icon.foreground tab.inactiveForeground tab.unfocusedInactiveForeground panelTitle.inactiveForeground breadcrumb.foreground input.placeholderForeground editor.placeholder.foreground agentsChatInput.placeholderForeground editorCodeLens.foreground editorInlayHint.foreground editorInlayHint.typeForeground editorInlayHint.parameterForeground peekViewTitleDescription.foreground peekViewResult.lineForeground textPreformat.foreground editorLineNumber.foreground gitDecoration.ignoredResourceForeground list.deemphasizedForeground editorGhostText.foreground editorGutter.foldingControlForeground git.blame.editorDecorationForeground",
    );
    set(
        mix(p.muted, bg, 0.3),
        "disabledForeground editorLineNumber.dimmedForeground editorWordWrapIndicator.foreground",
    );
    set(
        bg,
        "editor.background editorGutter.background editorPane.background tab.activeBackground tab.selectedBackground tab.unfocusedActiveBackground breadcrumb.background editorStickyScroll.background editorStickyScrollGutter.background terminal.background surface.background agents.background agentsPanel.background agentsChatInput.background input.background dropdown.background dropdown.listBackground checkbox.background settings.dropdownBackground settings.textInputBackground settings.numberInputBackground settings.checkboxBackground peekViewEditor.background peekViewEditorGutter.background minimap.background editorCommentsWidget.replyInputBackground",
    );
    set(
        side,
        "sideBar.background sideBarSectionHeader.background panel.background editorGroupHeader.tabsBackground editorGroupHeader.connectedTabsBackground editorGroupHeader.noTabsBackground tab.inactiveBackground tab.unfocusedInactiveBackground editorWidget.background editorHoverWidget.background editorSuggestWidget.background quickInput.background quickInputTitle.background menu.background notifications.background notificationCenterHeader.background breadcrumbPicker.background peekViewResult.background peekViewTitle.background debugToolBar.background welcomePage.tileBackground textBlockQuote.background textCodeBlock.background textPreformat.background keybindingLabel.background chat.requestBubbleBackground editorMarkerNavigation.background listFilterWidget.background",
    );
    set(p.frame, "titleBar.activeBackground activityBar.background");
    set(mix(p.frame, bg, 0.12), "titleBar.inactiveBackground");
    set(
        on_frame,
        "titleBar.activeForeground activityBar.foreground commandCenter.foreground commandCenter.activeForeground modernActivityBarItem.activeForeground",
    );
    set(
        quiet_frame,
        "titleBar.inactiveForeground activityBar.inactiveForeground commandCenter.inactiveForeground",
    );
    set(
        frame_mark,
        "activityBar.activeBorder activityBar.activeFocusBorder activityBarTop.activeBorder",
    );
    set(
        alpha(on_frame, 0.14),
        "activityBar.activeBackground modernActivityBarItem.activeBackground commandCenter.activeBackground menubar.selectionBackground",
    );
    set(
        alpha(on_frame, 0.09),
        "commandCenter.background modernActivityBarItem.hoverBackground",
    );
    set(
        alpha(on_frame, 0.28),
        "commandCenter.border commandCenter.activeBorder commandCenter.inactiveBorder",
    );
    set(
        mix(p.frame, on_frame, 0.12),
        "titleBar.border activityBar.border modernActivityBar.border",
    );
    set(
        line,
        "sideBar.border sideBarSectionHeader.border panel.border panelSection.border panelSectionHeader.border editorGroup.border editorGroupHeader.tabsBorder tab.border tab.lastPinnedBorder tab.divider surface.border agentsPanel.border terminal.border browser.border editorStickyScroll.border editorOverviewRuler.border pickerGroup.border textSeparator.foreground textBlockQuote.border notifications.border settings.headerBorder editorRuler.foreground editorIndentGuide.background1 list.dropBackground keybindingTable.headerBackground",
    );
    set(mix(bg, text, 0.38), "editorIndentGuide.activeBackground1");
    set(mix(bg, text, 0.26), "editorWhitespace.foreground");
    set(
        edge,
        "widget.border editorWidget.border editorHoverWidget.border editorSuggestWidget.border menu.border menu.separatorBackground dropdown.border settings.dropdownBorder settings.dropdownListBorder notificationCenter.border notificationToast.border inlineChat.border agentsChatInput.border agentsNewSessionButton.border button.secondaryBorder keybindingLabel.border keybindingLabel.bottomBorder panelInput.border chat.requestBorder",
    );
    set(
        mix(side, text, 0.42),
        "input.border settings.textInputBorder settings.numberInputBorder checkbox.border settings.checkboxBorder",
    );
    set(
        hover,
        "list.hoverBackground tab.hoverBackground tab.unfocusedHoverBackground button.secondaryBackground agentsNewSessionButton.background editorStickyScrollHover.background chat.requestBubbleHoverBackground statusBarItem.compactHoverBackground settings.rowHoverBackground settings.focusedRowBackground",
    );
    set(
        mix(side, text, 0.13),
        "list.inactiveSelectionBackground list.inactiveFocusBackground button.secondaryHoverBackground agentsNewSessionButton.hoverBackground",
    );
    set(
        picked,
        "list.activeSelectionBackground list.focusBackground quickInputList.focusBackground menu.selectionBackground editorSuggestWidget.selectedBackground peekViewResult.selectionBackground inputOption.activeBackground actionBar.toggledBackground",
    );
    set(
        alpha(text, 0.10),
        "toolbar.hoverBackground inputOption.hoverBackground editor.hoverHighlightBackground editorInlayHint.background editorInlayHint.typeBackground editorInlayHint.parameterBackground",
    );
    set(
        alpha(text, 0.17),
        "toolbar.activeBackground editor.wordHighlightBackground editor.wordHighlightTextBackground",
    );
    set(alpha(text, 0.24), "editor.wordHighlightStrongBackground");
    set(
        clear,
        "list.focusOutline editorSuggestWidget.focusOutline menu.selectionBorder tab.activeBorder tab.unfocusedActiveBorder statusBar.border editor.lineHighlightBorder editor.findMatchHighlightBorder",
    );
    set(
        accent,
        "focusBorder editorCursor.foreground editorMultiCursor.primary.foreground editorMultiCursor.secondary.foreground terminalCursor.foreground textLink.foreground textLink.activeForeground editorLink.activeForeground notificationLink.foreground button.background button.border extensionButton.prominentBackground badge.background activityBarBadge.background agentsBadge.background agentsUnreadBadge.background progressBar.background tab.activeBorderTop tab.selectedBorderTop panelTitle.activeBorder terminal.tab.activeBorder list.highlightForeground editorSuggestWidget.highlightForeground editorHoverWidget.highlightForeground pickerGroup.foreground inputOption.activeBorder settings.modifiedItemIndicator peekView.border agentsChatInput.focusBorder agentsGradient.tintColor welcomePage.progress.foreground sash.hoverBorder editorBracketMatch.border editor.findMatchBorder editorLineNumber.activeForeground chat.inputWorkingBorderColor1 chat.slashCommandForeground chat.editedFileForeground tab.dragAndDropBorder terminal.findMatchBorder",
    );
    let on_picked = if contrast(accent, picked) >= 4.6 {
        accent
    } else {
        text
    };
    set(
        on_picked,
        "list.focusHighlightForeground quickInputList.focusHighlightForeground editorSuggestWidget.focusHighlightForeground",
    );
    set(alpha(accent, 0.5), "tab.unfocusedActiveBorderTop");
    set(
        alpha(accent, 0.18),
        "chat.slashCommandBackground editorBracketMatch.background editorGroup.dropBackground terminal.dropBackground",
    );
    set(
        on_accent,
        "button.foreground extensionButton.prominentForeground badge.foreground activityBarBadge.foreground agentsBadge.foreground agentsUnreadBadge.foreground editorCursor.background terminalCursor.background",
    );
    set(
        lift(accent),
        "button.hoverBackground extensionButton.prominentHoverBackground",
    );
    set(
        p.selection,
        "editor.selectionBackground terminal.selectionBackground",
    );
    set(
        mix(bg, p.selection, 0.6),
        "editor.inactiveSelectionBackground terminal.inactiveSelectionBackground",
    );
    set(
        alpha(p.selection, 0.6),
        "editor.selectionHighlightBackground minimap.selectionHighlight",
    );
    set(
        mix(bg, text, 0.06),
        "editor.lineHighlightBackground editor.inactiveLineHighlightBackground",
    );
    set(
        alpha(p.yellow, 0.1),
        "editor.rangeHighlightBackground editor.findRangeHighlightBackground",
    );
    set(
        alpha(p.yellow, 0.2),
        "editor.findMatchBackground terminal.findMatchBackground peekViewEditor.matchHighlightBackground peekViewResult.matchHighlightBackground",
    );
    set(
        alpha(p.yellow, 0.13),
        "editor.findMatchHighlightBackground terminal.findMatchHighlightBackground",
    );
    set(
        p.yellow,
        "editorOverviewRuler.findMatchForeground terminalOverviewRuler.findMatchForeground minimap.findMatchHighlight",
    );

    set(
        p.statusbar,
        "statusBar.background statusBar.inactiveBackground statusBar.noFolderBackground statusBar.debuggingBackground statusBarItem.prominentBackground statusBarItem.remoteBackground",
    );
    set(
        on_status,
        "statusBar.foreground statusBar.noFolderForeground statusBar.debuggingForeground statusBarItem.prominentForeground statusBarItem.remoteForeground statusBarItem.hoverForeground statusBar.focusBorder statusBarItem.focusBorder statusBarItem.errorForeground statusBarItem.warningForeground statusBarItem.remoteHoverForeground statusBarItem.prominentHoverForeground",
    );
    set(
        lift(p.statusbar),
        "statusBarItem.hoverBackground statusBarItem.activeBackground statusBarItem.prominentHoverBackground statusBarItem.remoteHoverBackground statusBarItem.errorHoverBackground statusBarItem.errorBackground statusBarItem.warningBackground",
    );

    set(
        p.red,
        "errorForeground editorError.foreground list.errorForeground list.invalidItemForeground problemsErrorIcon.foreground notificationsErrorIcon.foreground editorOverviewRuler.errorForeground editorOverviewRuler.deletedForeground editorGutter.deletedBackground gitDecoration.deletedResourceForeground gitDecoration.stageDeletedResourceForeground chat.linesRemovedForeground charts.red inputValidation.errorBorder activityErrorBadge.background editorMarkerNavigationError.background editorBracketHighlight.unexpectedBracket.foreground",
    );
    set(
        p.yellow,
        "editorWarning.foreground list.warningForeground problemsWarningIcon.foreground notificationsWarningIcon.foreground editorOverviewRuler.warningForeground gitDecoration.modifiedResourceForeground gitDecoration.stageModifiedResourceForeground charts.yellow inputValidation.warningBorder activityWarningBadge.background editorMarkerNavigationWarning.background editorLightBulb.foreground",
    );
    set(
        p.blue,
        "editorInfo.foreground editorHint.foreground problemsInfoIcon.foreground notificationsInfoIcon.foreground editorOverviewRuler.infoForeground editorOverviewRuler.modifiedForeground editorGutter.modifiedBackground charts.blue charts.lines inputValidation.infoBorder editorMarkerNavigationInfo.background editorLightBulbAutoFix.foreground gitDecoration.renamedResourceForeground gitDecoration.submoduleResourceForeground",
    );
    set(
        p.green,
        "gitDecoration.addedResourceForeground gitDecoration.untrackedResourceForeground editorOverviewRuler.addedForeground editorGutter.addedBackground chat.linesAddedForeground charts.green testing.iconPassed ports.iconRunningProcessForeground",
    );
    set(
        p.purple,
        "charts.purple gitDecoration.conflictingResourceForeground",
    );
    set(p.number, "charts.orange");
    set(ink_on(p.red), "activityErrorBadge.foreground");
    set(ink_on(p.yellow), "activityWarningBadge.foreground");
    set(
        mix(side, p.red, 0.14),
        "inputValidation.errorBackground editorMarkerNavigationError.headerBackground",
    );
    set(
        mix(side, p.yellow, 0.14),
        "inputValidation.warningBackground editorMarkerNavigationWarning.headerBackground",
    );
    set(
        mix(side, p.blue, 0.14),
        "inputValidation.infoBackground editorMarkerNavigationInfo.headerBackground",
    );
    set(mix(side, accent, 0.18), "banner.background");
    set(accent, "banner.iconForeground");
    set(alpha(p.green, 0.13), "diffEditor.insertedLineBackground");
    set(alpha(p.green, 0.22), "diffEditor.insertedTextBackground");
    set(alpha(p.red, 0.13), "diffEditor.removedLineBackground");
    set(alpha(p.red, 0.22), "diffEditor.removedTextBackground");
    set(
        alpha(text, 0.18),
        "scrollbarSlider.background minimapSlider.background diffEditor.diagonalFill",
    );
    set(
        alpha(text, 0.28),
        "scrollbarSlider.hoverBackground minimapSlider.hoverBackground",
    );
    set(
        alpha(text, 0.38),
        "scrollbarSlider.activeBackground minimapSlider.activeBackground",
    );
    set(
        alpha(Rgba::rgb(0, 0, 0), 0.25),
        "scrollbar.shadow widget.shadow editorStickyScroll.shadow listFilterWidget.shadow",
    );
    set(
        alpha(p.blue, 0.10),
        "editorCommentsWidget.rangeBackground editorCommentsWidget.rangeActiveBackground editor.foldBackground",
    );
    set(clear, "keybindingTable.rowsBackground");

    // Brackets take turns through the palette.
    for (n, c) in [accent, p.function, p.purple, p.string, p.number, p.cyan]
        .into_iter()
        .enumerate()
    {
        set(
            c,
            &format!(
                "editorBracketHighlight.foreground{} confetti.color{}",
                n + 1,
                n + 1
            ),
        );
    }
    for (kinds, c) in [
        ("class struct enumerator interface typeParameter", p.ty),
        ("function method constructor", p.function),
        ("keyword operator", p.keyword),
        ("constant enumeratorMember unit color", p.number),
        ("field property variable reference", p.variable),
        ("snippet text file folder", p.muted),
        ("event module namespace package", p.purple),
    ] {
        for kind in kinds.split(' ') {
            set(c, &format!("symbolIcon.{kind}Foreground"));
        }
    }

    // The terminal's black and white stay apart from its background.
    let (black, white) = if luminance(bg) < 0.3 {
        (mix(bg, text, 0.5), text)
    } else {
        (text, p.muted)
    };
    for (name, c) in [
        ("Black", black),
        ("Red", p.red),
        ("Green", p.green),
        ("Yellow", p.yellow),
        ("Blue", p.blue),
        ("Magenta", p.purple),
        ("Cyan", p.cyan),
        ("White", white),
    ] {
        set(c, &format!("terminal.ansi{name}"));
        set(mix(c, text, 0.16), &format!("terminal.ansiBright{name}"));
    }
    out
}

/// The code colors, as TextMate rules.
fn token_colors(p: &Palette) -> Value {
    let quiet = mix(p.text, p.background, 0.22);
    let rule = |scopes: &str, c: Rgba, font: Option<&str>| {
        let mut settings = json!({ "foreground": c.to_hex() });
        if let Some(font) = font {
            settings["fontStyle"] = font.into();
        }
        json!({ "scope": scopes.split(' ').collect::<Vec<_>>(), "settings": settings })
    };
    json!([
        rule("comment", p.comment, Some("italic")),
        rule(
            "keyword storage keyword.operator.new keyword.operator.expression variable.language",
            p.keyword,
            None
        ),
        rule("keyword.operator punctuation meta.brace", quiet, None),
        rule("string markup.inline.raw", p.string, None),
        rule(
            "constant.numeric constant.language constant.other support.constant keyword.other.unit variable.other.constant",
            p.number,
            None
        ),
        rule("constant.character string.regexp", p.cyan, None),
        rule(
            "entity.name.function support.function entity.name.command entity.other.keyframe-offset",
            p.function,
            None
        ),
        rule(
            "entity.name.type entity.name.class entity.name.namespace support.type support.class storage.type.cs",
            p.ty,
            None
        ),
        rule(
            "variable meta.embedded storage.modifier.import entity.name.label",
            p.variable,
            None
        ),
        rule("variable.parameter", p.variable, Some("italic")),
        rule(
            "variable.other.property support.type.property-name",
            p.blue,
            None
        ),
        rule("entity.name.tag", p.keyword, None),
        rule("entity.other.attribute-name", p.function, None),
        rule("markup.heading", p.accent, Some("bold")),
        rule("markup.bold", p.text, Some("bold")),
        rule("markup.italic", p.text, Some("italic")),
        rule("markup.underline.link", p.blue, Some("underline")),
        rule("markup.quote", p.comment, None),
        rule("markup.inserted", p.green, None),
        rule("markup.deleted invalid", p.red, None),
        rule("markup.changed", p.yellow, None),
    ])
}

/// The palette as a VS Code color theme; `extra` colors replace the derived ones.
pub fn theme_json(p: &Palette, variant: Variant, extra: Option<&Map<String, Value>>) -> Value {
    let mut colors = workbench_colors(p);
    for (key, value) in extra.into_iter().flatten() {
        colors.insert(key.clone(), value.clone());
    }
    json!({
        "type": match variant { Variant::Day => "light", Variant::Night => "dark" },
        "semanticHighlighting": true,
        "colors": colors,
        "tokenColors": token_colors(p),
    })
}

pub(crate) fn load(
    name: &str,
    p: &Palette,
    variant: Variant,
    extra: Option<&Map<String, Value>>,
) -> Result<Theme, ThemeError> {
    Theme::from_json_as(
        name,
        &theme_json(p, variant, extra).to_string(),
        &|_| None,
        Some(variant.kind()),
    )
}

/// The palette `theme` comes closest to, for a preview of a theme that is not a pack.
pub fn palette_of(theme: &Theme) -> Palette {
    let color = |key: &str| theme.drawn_color(key);
    let text = theme.color_or("editor.foreground", color("foreground"));
    let token = |capture: &str| theme.style_for_capture(capture).foreground.unwrap_or(text);
    Palette {
        background: color("editor.background"),
        sidebar: color("sideBar.background"),
        frame: color("titleBar.activeBackground"),
        statusbar: color("statusBar.background"),
        text,
        muted: color("descriptionForeground"),
        accent: color("button.background"),
        selection: color("editor.selectionBackground"),
        keyword: token("keyword"),
        string: token("string"),
        number: token("number"),
        function: token("function"),
        ty: token("type"),
        variable: token("variable"),
        comment: token("comment"),
        red: color("editorError.foreground"),
        yellow: color("editorWarning.foreground"),
        green: color("gitDecoration.addedResourceForeground"),
        blue: color("editorInfo.foreground"),
        purple: color("terminal.ansiMagenta"),
        cyan: color("terminal.ansiCyan"),
    }
}

/// A pack read from a file.
#[derive(Clone, Debug)]
pub struct UserPack {
    pub name: Option<String>,
    pub about: Option<String>,
    /// The halves the file has, day first.
    pub halves: Vec<(Variant, Palette, Map<String, Value>)>,
    /// What to tell its author: colors missing, misspelt or hard to read.
    pub notes: Vec<String>,
}

/// The pack `raw` describes; `None` when it is an ordinary color theme.
pub fn read_pack(raw: &Map<String, Value>) -> Option<UserPack> {
    let text = |key: &str| {
        let s = raw.get(key)?.as_str()?.trim();
        (!s.is_empty()).then(|| s.to_string())
    };
    let mut notes = Vec::new();
    let halves: Vec<_> = Variant::BOTH
        .into_iter()
        .filter_map(|v| {
            let half = raw.get(v.key())?.as_object()?;
            Some((v, read_palette(v, half, &mut notes), read_extra(half)))
        })
        .collect();
    (!halves.is_empty()).then(|| UserPack {
        name: text("name"),
        about: text("about"),
        halves,
        notes,
    })
}

fn read_extra(half: &Map<String, Value>) -> Map<String, Value> {
    half.get("extra")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// A color that is missing or not a color is the starter pack's.
fn read_palette(v: Variant, half: &Map<String, Value>, notes: &mut Vec<String>) -> Palette {
    let mut colors = PACKS[0].palette(v).colors();
    for (slot, (field, _)) in colors.iter_mut().zip(FIELDS) {
        match half.get(*field) {
            None => notes.push(format!("{} has no \u{201c}{field}\u{201d}", v.key())),
            Some(value) => match value.as_str().map(str::trim).and_then(Rgba::parse) {
                Some(c) => *slot = Rgba { a: 1., ..c },
                None => notes.push(format!("{} {field} {value} is not a color", v.key())),
            },
        }
    }
    for key in half.keys() {
        if key != "extra" && !FIELDS.iter().any(|(f, _)| f == key) {
            notes.push(format!("{} has an unknown \u{201c}{key}\u{201d}", v.key()));
        }
    }
    let palette = Palette::from_colors(colors);
    for ((field, _), c) in FIELDS.iter().zip(palette.colors()).skip(4) {
        let want = match *field {
            "text" => 4.5,
            // Not text.
            "selection" => continue,
            _ => 3.,
        };
        let got = contrast(c, palette.background);
        if got < want {
            notes.push(format!(
                "{} {field} is hard to read on its background ({got:.1}:1, aim for {want}:1)",
                v.key()
            ));
        }
    }
    palette
}

/// A pack file to edit, named `name` and filled with `pack`'s colors, every one explained.
pub fn template(pack: &Pack, name: &str) -> String {
    let mut out = String::from(
        "// A theme for notvscode. Make it yours:\n\
         //   1. Change the name, then any color. A color is \"#RRGGBB\".\n\
         //   2. Save this file.\n\
         //   3. In notvscode, open Settings > Themes and choose Import Theme.\n\
         // After that, press Edit on your theme there: every save shows at once.\n\
         // Keep \"day\" light and \"night\" dark. You can also delete one of them.\n",
    );
    let quote = |s: &str| Value::String(s.to_string()).to_string();
    out += &format!("{{\n  \"name\": {},\n", quote(name));
    out += &format!("  \"about\": {},\n", quote("A few words about your theme."));
    for v in Variant::BOTH {
        out += &format!("  \"{}\": {{\n", v.key());
        for ((field, help), c) in FIELDS.iter().zip(pack.palette(v).colors()) {
            let heading = match *field {
                "background" => "The big areas",
                "text" => "Words, buttons and selection",
                "keyword" => "Your code",
                "red" => "Signals, and the terminal",
                _ => "",
            };
            if !heading.is_empty() {
                out += &format!("    // {heading}\n");
            }
            let entry = format!("\"{field}\": \"{}\",", c.to_hex().to_uppercase());
            out += &format!("    {entry:<26} // {help}\n");
        }
        out += "    // For experts: any VS Code color id, over the ones made from the above.\n";
        out += "    \"extra\": {}\n";
        out += if v == Variant::Day { "  },\n" } else { "  }\n" };
    }
    out + "}\n"
}
