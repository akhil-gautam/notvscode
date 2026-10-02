//! Which links leave the app. Text from an agent, or from a page it summarised, can name any
//! scheme: `smb://` and `vnc://` mount or connect, an app's own scheme runs the app. Only
//! web and mail links are handed to the system, here and in the Markdown view.
use gpui::App;

/// Whether `target` is a web or mail link (`http`, `https`, `mailto`, in any case).
pub fn is_web_link(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

/// Open `target` in the system's browser or mail app if it is a web link; false (and nothing
/// opened) for every other scheme.
pub fn open_web_link(target: &str, cx: &mut App) -> bool {
    let web = is_web_link(target);
    if web {
        cx.open_url(target);
    }
    web
}

#[cfg(test)]
mod tests {
    use super::is_web_link;

    #[test]
    fn only_web_and_mail_links_are_web_links() {
        for ok in ["http://a", "https://a/b?c", "HTTPS://A", "mailto:a@b.c"] {
            assert!(is_web_link(ok), "{ok}");
        }
        for no in [
            "smb://h/s",
            "vnc://h",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "httpx://h",
            "src/main.rs:12",
            "",
        ] {
            assert!(!is_web_link(no), "{no}");
        }
    }
}
