//! What runs in a page before its own content: the API an extension's page talks to its
//! extension with, the theme's colours and the looks every page starts from.
use serde_json::{Value, json};

/// The scheme of the pages' addresses.
pub const SCHEME: &str = "nv-page";

/// The name the page's script has for the app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const HANDLER: &str = "nvPage";

/// The looks VS Code gives every page before its own. They are in a layer, so that anything
/// the page says itself wins.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LOOKS: &str = "@layer vscode-default {
html { scrollbar-color: var(--vscode-scrollbarSlider-background) transparent; }
body { overscroll-behavior-x: none; background-color: transparent; color: var(--vscode-editor-foreground);
  font-family: var(--vscode-font-family); font-weight: var(--vscode-font-weight);
  font-size: var(--vscode-font-size); margin: 0; padding: 0 20px; }
img, video { max-width: 100%; max-height: 100%; }
a, a code { color: var(--vscode-textLink-foreground); }
a:hover { color: var(--vscode-textLink-activeForeground); }
a:focus, input:focus, select:focus, textarea:focus {
  outline: 1px solid var(--vscode-focusBorder); outline-offset: -1px; }
code { font-family: var(--vscode-editor-font-family); color: var(--vscode-textPreformat-foreground);
  background-color: var(--vscode-textPreformat-background); padding: 1px 3px; border-radius: 4px; }
pre code { padding: 0; }
blockquote { background: var(--vscode-textBlockQuote-background);
  border-color: var(--vscode-textBlockQuote-border); }
kbd { background-color: var(--vscode-keybindingLabel-background); color: var(--vscode-keybindingLabel-foreground);
  border: 1px solid var(--vscode-keybindingLabel-border); border-radius: 3px; padding: 1px 3px; }
}";

/// The script a page starts with. `before` is the owner's ([`theme_script`] and the state).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn start(before: &str) -> String {
    let (handler, looks) = (json!(HANDLER), json!(LOOKS));
    format!(
        r#"(() => {{
const app = window.webkit.messageHandlers[{handler}];
const send = (kind, value) => {{
  const text = JSON.stringify(value);
  if (text !== undefined) app.postMessage(JSON.stringify([kind, text]));
}};
let taken = false, state;
const nv = {{
  state(s) {{ state = s; }},
  post(m) {{ window.dispatchEvent(new MessageEvent('message', {{ data: m, origin: window.origin }})); }},
  theme(t) {{
    nv.now = t;
    const root = document.documentElement, body = document.body;
    if (root) for (const name in t.colors) root.style.setProperty(name, t.colors[name]);
    if (body) {{
      body.classList.remove('vscode-light', 'vscode-dark', 'vscode-high-contrast', 'vscode-high-contrast-light');
      body.classList.add(...t.classes);
      body.dataset.vscodeThemeKind = t.classes[0];
      body.dataset.vscodeThemeId = t.id;
    }}
  }},
}};
Object.defineProperty(window, '__nv', {{ value: Object.freeze({{ post: nv.post, theme: nv.theme }}) }});
window.acquireVsCodeApi = () => {{
  if (taken) throw new Error('An instance of the VS Code API has already been acquired');
  taken = true;
  return Object.freeze({{
    postMessage(m) {{ send('message', m); }},
    setState(s) {{ state = s; send('state', s); return s; }},
    getState() {{ return state; }},
  }});
}};
{before}
try {{
  const looks = new CSSStyleSheet();
  looks.replaceSync({looks});
  document.adoptedStyleSheets = [looks, ...document.adoptedStyleSheets];
}} catch (e) {{}}
window.addEventListener('load', () => send('loaded', 1));
document.addEventListener('DOMContentLoaded', () => {{ if (nv.now) nv.theme(nv.now); }});
}})();"#
    )
}

/// A script that gives the page the theme: its `id`, whether it is light and of high contrast,
/// and the CSS variables. `start` is for [`crate::Options::before`], else for
/// [`crate::Page::run`].
pub fn theme_script(
    id: &str,
    light: bool,
    high_contrast: bool,
    variables: impl IntoIterator<Item = (String, String)>,
    start: bool,
) -> String {
    let classes = match (light, high_contrast) {
        (true, true) => json!(["vscode-high-contrast-light", "vscode-high-contrast"]),
        (false, true) => json!(["vscode-high-contrast"]),
        (true, false) => json!(["vscode-light"]),
        (false, false) => json!(["vscode-dark"]),
    };
    let colors: serde_json::Map<String, Value> = variables
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect();
    let theme = json!({"id": id, "classes": classes, "colors": colors});
    let who = if start { "nv" } else { "window.__nv" };
    format!("{who}.theme({});", inert(&theme.to_string()))
}

/// A script for [`crate::Options::before`]: what the page kept the last time, as JSON.
pub fn state_script(state: &str) -> String {
    format!("nv.state({});", inert(state))
}

pub(crate) fn post(message: &str) -> String {
    format!("window.__nv.post({});", inert(message))
}

/// JSON is a script's text but for two characters older engines take for line ends.
fn inert(json: &str) -> String {
    json.replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_a_script_that_says_it() {
        let text = post("{\"a\":\"\u{2028}</script>\"}");
        assert_eq!(text, "window.__nv.post({\"a\":\"\\u2028</script>\"});");
    }

    #[test]
    fn the_theme_names_its_kind() {
        let one = [("--vscode-foreground".to_string(), "#fff".to_string())];
        let dark = theme_script("Dark", false, false, one.clone(), true);
        assert!(dark.starts_with("nv.theme(") && dark.contains(r#"["vscode-dark"]"#));
        assert!(dark.contains(r##""--vscode-foreground":"#fff""##));
        let light = theme_script("HC", true, true, one, false);
        assert!(light.starts_with("window.__nv.theme("));
        assert!(light.contains(r#"["vscode-high-contrast-light","vscode-high-contrast"]"#));
    }
}
