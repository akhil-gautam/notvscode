use nv_command::{Args, CommandId, CommandMeta, Registry};

fn meta(id: &'static str, title: &'static str) -> CommandMeta {
    CommandMeta {
        id: CommandId(id),
        title,
        category: Some("View"),
    }
}

#[test]
fn register_and_get_by_str_id() {
    let mut reg: Registry<u32> = Registry::new();
    reg.register(meta("workbench.action.togglePanel", "Toggle Panel"), 7)
        .unwrap();
    let entry = reg.get("workbench.action.togglePanel").expect("registered");
    assert_eq!(entry.handler, 7);
    assert_eq!(entry.meta.title, "Toggle Panel");
    assert!(reg.contains("workbench.action.togglePanel"));
    assert!(!reg.contains("nope"));
}

#[test]
fn duplicate_registration_is_an_error() {
    let mut reg: Registry<()> = Registry::new();
    reg.register(meta("a.b", "A"), ()).unwrap();
    let err = reg.register(meta("a.b", "A again"), ()).unwrap_err();
    assert_eq!(err.to_string(), "command already registered: a.b");
}

#[test]
fn iter_is_sorted_by_title() {
    let mut reg: Registry<()> = Registry::new();
    reg.register(meta("z.z", "Zebra"), ()).unwrap();
    reg.register(meta("a.a", "Apple"), ()).unwrap();
    reg.register(meta("m.m", "Mango"), ()).unwrap();
    let titles: Vec<_> = reg.iter().map(|e| e.meta.title).collect();
    assert_eq!(titles, ["Apple", "Mango", "Zebra"]);
    assert_eq!(reg.len(), 3);
}

#[test]
fn args_typed_access() {
    let args = Args(serde_json::json!({ "to": "left", "count": 3 }));
    assert_eq!(args.get::<String>("to").as_deref(), Some("left"));
    assert_eq!(args.get::<u32>("count"), Some(3));
    assert_eq!(args.get::<u32>("missing"), None);
    assert!(Args::none().get::<u32>("x").is_none());
}

#[test]
fn command_id_display() {
    assert_eq!(CommandId("a.b").to_string(), "a.b");
}
