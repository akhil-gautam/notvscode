//! Resource links from the host are percent-encoded `file://` uris; the bridges hand the CLI
//! the plain path (pre-audit T14-02).
use nv_adapters::file_uri_path;

#[test]
fn a_file_uri_becomes_its_decoded_path() {
    assert_eq!(
        file_uri_path("file:///w/my%20dir/caf%C3%A9.rs"),
        "/w/my dir/café.rs"
    );
    assert_eq!(file_uri_path("file:///w/a.rs"), "/w/a.rs");
}

#[test]
fn a_stray_percent_and_other_uris_are_kept() {
    assert_eq!(file_uri_path("file:///w/100%.txt"), "/w/100%.txt");
    assert_eq!(file_uri_path("file:///w/%zz"), "/w/%zz");
    assert_eq!(file_uri_path("https://x/a%20b"), "https://x/a%20b");
}
