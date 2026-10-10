use nv_jsonc::{append_array_element, remove_array_element, set_array_element_property};

const OBJ: &str = "{\n    \"key\": \"cmd+k\",\n    \"command\": \"a.b\"\n}";

#[test]
fn append_adds_an_element_keeping_comments_and_indentation() {
    let text = "// header\n[\n    // first\n    { \"key\": \"a\", \"command\": \"x\" }\n]\n";
    let out = append_array_element(text, OBJ).unwrap();
    assert_eq!(
        out,
        "// header\n[\n    // first\n    { \"key\": \"a\", \"command\": \"x\" },\n    {\n        \"key\": \"cmd+k\",\n        \"command\": \"a.b\"\n    }\n]\n"
    );
    // Into an empty array, and into a blank file.
    assert_eq!(append_array_element("[]", "1").unwrap(), "[\n    1\n]");
    assert_eq!(append_array_element("[\n]", "1").unwrap(), "[\n    1\n]");
    assert_eq!(append_array_element("", "1").unwrap(), "[\n    1\n]");
    assert_eq!(
        append_array_element("// only a comment\n", "1").unwrap(),
        "[\n    1\n]// only a comment\n".replace("]//", "] //")
    );
}

#[test]
fn remove_deletes_the_element_and_its_comma() {
    let text = "[\n    { \"a\": 1 },\n    { \"a\": 2 },\n    { \"a\": 3 }\n]";
    assert_eq!(
        remove_array_element(text, 0).unwrap(),
        "[\n    { \"a\": 2 },\n    { \"a\": 3 }\n]"
    );
    assert_eq!(
        remove_array_element(text, 1).unwrap(),
        "[\n    { \"a\": 1 },\n    { \"a\": 3 }\n]"
    );
    assert_eq!(
        remove_array_element(text, 2).unwrap(),
        "[\n    { \"a\": 1 },\n    { \"a\": 2 }\n]"
    );
    assert_eq!(
        remove_array_element("[\n    { \"a\": 1 }\n]", 0).unwrap(),
        "[\n]"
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
