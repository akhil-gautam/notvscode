//! Quick navigate: a picker opened by a chord (Ctrl+Tab) accepts its active row when the
//! chord's modifier is released (VS Code's `registerQuickNavigation`).
use gpui::{Entity, Hsla, Modifiers, TestAppContext, WindowHandle};
use nv_palette::{
    Glyph, KeybindingLabelStyle, QuickNavigate, QuickPick, QuickPickEvent, QuickPickItem,
    QuickPickStyle, ReleaseKey,
};
use nv_widgets::TextInputStyle;
use std::{cell::RefCell, rc::Rc};

fn style() -> QuickPickStyle {
    let c = Hsla::default();
    QuickPickStyle {
        background: c,
        border: c,
        foreground: c,
        description: c,
        focus_background: c,
        focus_foreground: c,
        focus_highlight: c,
        focus_icon_foreground: c,
        focus_outline: None,
        hover_background: c,
        hover_foreground: c,
        highlight: c,
        separator_border: c,
        separator_foreground: c,
        keybinding: KeybindingLabelStyle {
            background: c,
            foreground: c,
            border: c,
            bottom_border: c,
            row_border_hc: None,
        },
        input_border: c,
        input: TextInputStyle {
            background: c,
            foreground: c,
            placeholder: c,
            selection: c,
            cursor: c,
        },
    }
}

#[test]
fn focused_row_icon_and_description_take_the_focus_colours() {
    let glyph = Hsla {
        h: 0.1,
        s: 0.5,
        l: 0.4,
        a: 1.0,
    };
    let mut st = style();
    st.foreground = Hsla {
        h: 0.0,
        a: 1.0,
        ..glyph
    };
    st.focus_foreground = Hsla {
        h: 0.3,
        a: 1.0,
        ..glyph
    };
    st.description = Hsla {
        h: 0.6,
        a: 1.0,
        ..glyph
    };
    st.focus_icon_foreground = Hsla {
        h: 0.8,
        a: 1.0,
        ..glyph
    };

    let icon = |color, keeps_color| Glyph {
        font_family: "codicon".into(),
        character: 'x',
        size: 16.,
        color,
        keeps_color,
    };
    let own = Some(glyph);
    assert_eq!(
        st.icon_color(true, &icon(own, false)),
        st.focus_icon_foreground
    );
    assert_eq!(
        st.icon_color(true, &icon(None, false)),
        st.focus_icon_foreground
    );
    // A file icon or a symbol in the label.
    assert_eq!(st.icon_color(true, &icon(own, true)), glyph);
    assert_eq!(st.icon_color(true, &icon(None, true)), st.focus_foreground);
    assert_eq!(st.icon_color(false, &icon(own, false)), glyph);
    assert_eq!(st.icon_color(false, &icon(None, true)), st.foreground);
    assert_eq!(st.description_color(true), st.focus_foreground);
    assert_eq!(st.description_color(false), st.description);
    assert_eq!(st.description_opacity(true), 1.0);
    assert_eq!(st.description_opacity(false), 0.7);
}

struct Rig {
    window: WindowHandle<QuickPick>,
    pick: Entity<QuickPick>,
    events: Rc<RefCell<Vec<QuickPickEvent>>>,
}

fn rig(cx: &mut TestAppContext, key: ReleaseKey) -> Rig {
    let window = cx.add_window(|window, cx| QuickPick::new("p", style(), window, cx));
    let pick = window.root(cx).unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|cx| {
        cx.subscribe(&pick, move |_, ev: &QuickPickEvent, _| {
            sink.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    window
        .update(cx, |p, _, cx| {
            let items = ["a", "b", "c"].map(QuickPickItem::new).to_vec();
            p.set_items(items, Some(1), cx);
            p.set_quick_navigate(Some(QuickNavigate {
                release_modifier: key,
            }));
        })
        .unwrap();
    events.borrow_mut().clear();
    Rig {
        window,
        pick,
        events,
    }
}

impl Rig {
    fn modifiers(&self, cx: &mut TestAppContext, m: Modifiers) {
        self.pick.update(cx, |p, cx| p.modifiers_changed(&m, cx));
    }

    fn accepted(&self) -> Vec<usize> {
        self.events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                QuickPickEvent::Accepted(r) => Some(*r),
                _ => None,
            })
            .collect()
    }
}

#[gpui::test]
fn releasing_the_navigate_modifier_accepts_the_active_item(cx: &mut TestAppContext) {
    let r = rig(cx, ReleaseKey::Control);
    r.modifiers(cx, Modifiers::control());
    assert_eq!(r.accepted(), Vec::<usize>::new(), "still held");
    r.modifiers(cx, Modifiers::default());
    assert_eq!(r.accepted(), [1]);
    let _ = &r.window;
}

#[gpui::test]
fn releasing_a_different_modifier_does_nothing(cx: &mut TestAppContext) {
    let r = rig(cx, ReleaseKey::Control);
    r.modifiers(cx, Modifiers::control() | Modifiers::shift());
    r.modifiers(cx, Modifiers::control());
    assert_eq!(r.accepted(), Vec::<usize>::new());
    r.modifiers(cx, Modifiers::default());
    assert_eq!(r.accepted(), [1]);
}

#[gpui::test]
fn shift_only_counts_when_no_other_modifier_is_held(cx: &mut TestAppContext) {
    let r = rig(cx, ReleaseKey::Shift);
    r.modifiers(cx, Modifiers::shift() | Modifiers::alt());
    r.modifiers(cx, Modifiers::alt());
    assert_eq!(r.accepted(), Vec::<usize>::new(), "alt is still down");
    r.modifiers(cx, Modifiers::default());
    assert_eq!(
        r.accepted(),
        Vec::<usize>::new(),
        "shift was released before"
    );
    let r = rig(cx, ReleaseKey::Shift);
    r.modifiers(cx, Modifiers::default());
    assert_eq!(r.accepted(), [1]);
}

#[gpui::test]
fn after_the_first_release_the_quick_navigate_is_over(cx: &mut TestAppContext) {
    let r = rig(cx, ReleaseKey::Alt);
    r.modifiers(cx, Modifiers::default());
    r.modifiers(cx, Modifiers::alt());
    r.modifiers(cx, Modifiers::default());
    assert_eq!(r.accepted(), [1]);
    r.pick
        .update(cx, |p, _| assert_eq!(p.quick_navigate(), None));
}

#[gpui::test]
fn the_command_key_releases_too(cx: &mut TestAppContext) {
    let r = rig(cx, ReleaseKey::Command);
    r.modifiers(cx, Modifiers::command());
    r.modifiers(cx, Modifiers::default());
    assert_eq!(r.accepted(), [1]);
}

#[gpui::test]
fn activate_last_selects_the_last_item(cx: &mut TestAppContext) {
    let r = rig(cx, ReleaseKey::Control);
    r.pick.update(cx, |p, cx| p.activate_last(cx));
    r.pick.update(cx, |p, _| assert_eq!(p.active(), Some(2)));
    r.modifiers(cx, Modifiers::default());
    assert_eq!(r.accepted(), [2]);
}
