use nv_jsonc::{append_array_element, remove_array_element, set_array_element_property};

const OBJ: &str = "{\n    \"key\": \"cmd+k\",\n    \"command\": \"a.b\"\n}";

#[test]
fn append_adds_an_element_keeping_comments_and_indentation() {
    let text = "// header\n[\n    // first\n    { \"key\": \"a\", \"command\": \"x\" }\n]\n";
    let out = append_array_element(text, OBJ).unwrap();
    // The line the element went on is formatted as a whole (`withFormatting`), the element
    // before it included.
    assert_eq!(
        out,
        "// header\n[\n    // first\n    {\n        \"key\": \"a\",\n        \"command\": \"x\"\n    },\n    {\n        \"key\": \"cmd+k\",\n        \"command\": \"a.b\"\n    }\n]\n"
    );
    // Into an empty array, and into a blank file.
    assert_eq!(append_array_element("[]", "1").unwrap(), "[\n    1\n]");
    assert_eq!(append_array_element("[\n]", "1").unwrap(), "[\n    1\n]");
    assert_eq!(append_array_element("", "1").unwrap(), "[\n    1\n]");
    // `setProperty` without a root puts the array first (keybindings.json adds `[]` before
    // it gets here, as `resolveAndValidate` does).
    assert_eq!(
        append_array_element("// only a comment\n", "1").unwrap(),
        "[\n    1\n] // only a comment\n"
    );
}

#[test]
fn remove_deletes_the_element_and_its_comma() {
    let text = "[\n    { \"a\": 1 },\n    { \"a\": 2 },\n    { \"a\": 3 }\n]";
    // The line the next element moves up to is formatted.
    assert_eq!(
        remove_array_element(text, 0).unwrap(),
        "[\n    {\n        \"a\": 2\n    },\n    { \"a\": 3 }\n]"
    );
    assert_eq!(
        remove_array_element(text, 1).unwrap(),
        "[\n    { \"a\": 1 },\n    {\n        \"a\": 3\n    }\n]"
    );
    assert_eq!(
        remove_array_element(text, 2).unwrap(),
        "[\n    { \"a\": 1 },\n    {\n        \"a\": 2\n    }\n]"
    );
    // The only element: everything between the brackets goes (C4 M-9).
    assert_eq!(
        remove_array_element("[\n    { \"a\": 1 }\n]", 0).unwrap(),
        "[]"
    );
    assert_eq!(remove_array_element(text, 3), None);
}

#[test]
fn set_property_replaces_adds_or_removes_a_field() {
    let text = "[\n    {\n        \"key\": \"a\",\n        \"command\": \"x\"\n    }\n]";
    let replaced = set_array_element_property(text, 0, "key", Some("\"b\"")).unwrap();
    assert!(replaced.contains("\"key\": \"b\""), "{replaced}");
    let added = set_array_element_property(text, 0, "when", Some("\"editorFocus\"")).unwrap();
    assert_eq!(
        added,
        "[\n    {\n        \"key\": \"a\",\n        \"command\": \"x\",\n        \"when\": \"editorFocus\"\n    }\n]"
    );
    let removed = set_array_element_property(added.as_str(), 0, "when", None).unwrap();
    assert_eq!(removed, text);
}

#[test]
fn non_arrays_return_none() {
    assert_eq!(append_array_element("{}", "1"), None);
    assert_eq!(append_array_element("{ \"a\": 1 }", "1"), None);
    assert_eq!(remove_array_element("{}", 0), None);
    assert_eq!(set_array_element_property("{}", 0, "a", Some("1")), None);
    assert_eq!(set_array_element_property("[1]", 0, "a", Some("1")), None);
}

#[test]
fn trailing_commas_and_comments_inside_elements_survive() {
    let text = "[\n    {\n        // why\n        \"key\": \"a\", /* x */\n        \"command\": \"x\",\n    },\n]";
    let out = set_array_element_property(text, 0, "key", Some("\"z\"")).unwrap();
    assert_eq!(
        out,
        "[\n    {\n        // why\n        \"key\": \"z\", /* x */\n        \"command\": \"x\",\n    },\n]"
    );
    let out = append_array_element(text, "2").unwrap();
    assert!(out.contains("// why") && out.contains("/* x */"), "{out}");
    assert!(out.ends_with("},\n    2,\n]"), "{out}");
}

/// P7C-FWC-C4M9: `setProperty` and its formatting in keybindings.json, byte for byte.
#[test]
fn edits_are_laid_out_with_the_files_indentation_and_line_breaks() {
    // A `when` added to a one-line element: the element's line is formatted.
    let one_line = "[\n    { \"key\": \"a\", \"command\": \"x\" }\n]";
    assert_eq!(
        set_array_element_property(one_line, 0, "when", Some("\"editorFocus\"")).unwrap(),
        "[\n    {\n        \"key\": \"a\",\n        \"command\": \"x\",\n        \"when\": \"editorFocus\"\n    }\n]"
    );
    // CRLF stays CRLF.
    let crlf = "[\r\n    { \"key\": \"a\", \"command\": \"x\" }\r\n]";
    assert_eq!(
        set_array_element_property(crlf, 0, "when", Some("\"w\"")).unwrap(),
        "[\r\n    {\r\n        \"key\": \"a\",\r\n        \"command\": \"x\",\r\n        \"when\": \"w\"\r\n    }\r\n]"
    );
    // A tab-indented file gets tabs.
    let tabs = "[\n\t{\n\t\t\"key\": \"a\",\n\t\t\"command\": \"x\"\n\t}\n]";
    assert_eq!(
        set_array_element_property(tabs, 0, "when", Some("\"w\"")).unwrap(),
        "[\n\t{\n\t\t\"key\": \"a\",\n\t\t\"command\": \"x\",\n\t\t\"when\": \"w\"\n\t}\n]"
    );
    assert_eq!(
        append_array_element(tabs, "{\"key\":\"b\",\"command\":\"y\"}").unwrap(),
        "[\n\t{\n\t\t\"key\": \"a\",\n\t\t\"command\": \"x\"\n\t},\n\t{\n\t\t\"key\": \"b\",\n\t\t\"command\": \"y\"\n\t}\n]"
    );
}

/// The last element of a one-line array goes whole (the bundle's deletion stops one byte short
/// of `]` minus one, which on one line would keep part of the element).
#[test]
fn the_last_element_of_a_one_line_array_goes_whole() {
    // The line is then formatted, as for any deletion.
    assert_eq!(
        remove_array_element("[1, 2, 3]", 2).unwrap(),
        "[\n    1,\n    2\n]"
    );
    assert_eq!(
        remove_array_element("[{\"a\": 1}, {\"a\": 2}]", 1).unwrap(),
        "[\n    {\n        \"a\": 1\n    }\n]"
    );
}
