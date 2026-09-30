use nv_lsp::lsp::Uri;
use nv_lsp::{path_to_uri, uri_to_path};
use std::{path::Path, str::FromStr};

#[test]
fn paths_are_encoded_like_vs_code() {
    let uri = path_to_uri(Path::new("/Users/me/My Project/a+b#1 é.rs"));
    assert_eq!(
        uri.as_str(),
        "file:///Users/me/My%20Project/a%2Bb%231%20%C3%A9.rs"
    );
    assert_eq!(
        path_to_uri(Path::new("/tmp/x-y_z.~/c:d")).as_str(),
        "file:///tmp/x-y_z.~/c%3Ad"
    );
}

#[test]
fn uris_decode_back_to_paths() {
    for p in ["/a/b.rs", "/Users/me/My Project/é 😀.ts", "/x/%41/100%"] {
        assert_eq!(
            uri_to_path(&path_to_uri(Path::new(p))).as_deref(),
            Some(Path::new(p))
        );
    }
    // Servers may leave characters unencoded, use lower-case hex or name the host.
    let loose = Uri::from_str("FILE://localhost/a%3ab/c%20d?x#y").unwrap();
    assert_eq!(uri_to_path(&loose).as_deref(), Some(Path::new("/a:b/c d")));
}

#[test]
fn other_uris_have_no_path() {
    for s in [
        "untitled:Untitled-1",
        "https://example.com/a",
        "file://server/share/a",
    ] {
        assert_eq!(uri_to_path(&Uri::from_str(s).unwrap()), None, "{s}");
    }
    // A path that does not decode to UTF-8.
    assert_eq!(uri_to_path(&Uri::from_str("file:///a%FF").unwrap()), None);
}
