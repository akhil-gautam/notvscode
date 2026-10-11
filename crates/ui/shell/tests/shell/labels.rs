//! Editor labels against VS Code's `labels.ts` and untitled naming.
use nv_shell::labels::{shorten, tab_descriptions, tildify, untitled_name};
use std::path::Path;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn shorten_matches_vs_code() {
    // Expected values traced by hand through VS Code 1.139.1's `shorten` (bundle `pre`).
    assert_eq!(shorten(&s(&["a"]), "/"), s(&["a"]));
    assert_eq!(shorten(&s(&["a", "b"]), "/"), s(&["a", "b"]));
    assert_eq!(
        shorten(&s(&["a/b", "c/d", "e/f"]), "/"),
        s(&["…/b", "…/d", "…/f"])
    );
    assert_eq!(shorten(&s(&["a", "a/b"]), "/"), s(&["a", "…/b"]));
    assert_eq!(shorten(&s(&["a/b", "a/b/c"]), "/"), s(&["…/b", "…/c"]));
    assert_eq!(shorten(&s(&["a", "b/a"]), "/"), s(&["a", "b/…"]));
    assert_eq!(shorten(&s(&["a/b/c", "d/b/c"]), "/"), s(&["a/…", "d/…"]));
    assert_eq!(
        shorten(&s(&["a/b/c/d", "a/b/e/d"]), "/"),
        s(&["…/c/…", "…/e/…"])
    );
    assert_eq!(shorten(&s(&["a/b/c", "d/b/C"]), "/"), s(&["…/c", "…/C"]));
    // Home-relative and absolute directories keep their prefix.
    assert_eq!(
        shorten(&s(&["~/p/a", "~/p/b"]), "/"),
        s(&["~/…/a", "~/…/b"])
    );
    assert_eq!(
        shorten(&s(&["/x/a/src", "/x/b/src"]), "/"),
        s(&["/x/a/…", "/x/b/…"])
    );
}

#[test]
fn same_name_tabs_get_descriptions() {
    let tabs = vec![
        ("main.rs".to_string(), Some("~/p/a".to_string())),
        ("main.rs".to_string(), Some("~/p/b".to_string())),
        ("lib.rs".to_string(), Some("~/p/a".to_string())),
        ("Untitled-1".to_string(), None),
    ];
    assert_eq!(tab_descriptions(&tabs), s(&["~/…/a", "~/…/b", "", ""]));
}

#[test]
fn tildify_writes_home_as_tilde() {
    let home = Some(Path::new("/Users/me"));
    assert_eq!(tildify(Path::new("/Users/me/p/a"), home), "~/p/a");
    // The bundle's `W5`: only `home/` becomes `~/`; the home directory itself is unchanged.
    assert_eq!(tildify(Path::new("/Users/me"), home), "/Users/me");
    assert_eq!(tildify(Path::new("/Users/me/"), home), "~/");
    assert_eq!(tildify(Path::new(""), home), "");
    assert_eq!(
        tildify(Path::new("/Users/me/p"), Some(Path::new("/Users/me/"))),
        "~/p"
    );
    if cfg!(target_os = "macos") {
        assert_eq!(
            tildify(Path::new("/users/ME/p"), home),
            "~/p",
            "macOS ignores case"
        );
    }
    assert_eq!(tildify(Path::new("/Users/meow/a"), home), "/Users/meow/a");
    assert_eq!(tildify(Path::new("/tmp"), None), "/tmp");
}

#[test]
fn untitled_names_come_from_the_first_line() {
    assert_eq!(
        untitled_name("  hello \t  world  ").as_deref(),
        Some("hello world")
    );
    assert_eq!(untitled_name(""), None);
    assert_eq!(untitled_name("   "), None);
    assert_eq!(untitled_name("!!! ..."), None, "no word");
    assert_eq!(untitled_name(".5").as_deref(), Some(".5"));
    let long = "a".repeat(50);
    assert_eq!(untitled_name(&long), Some("a".repeat(40)));
    // A surrogate pair across the 40-unit cut is left out whole.
    let emoji = format!("{}😀b", "a".repeat(39));
    assert_eq!(untitled_name(&emoji), Some("a".repeat(39)));
}
