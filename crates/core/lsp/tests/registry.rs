use nv_lsp::{Registry, SearchPath, ServerCommand};
use std::path::PathBuf;

#[test]
fn builtin_servers_cover_the_languages_vs_code_extensions_serve() {
    let registry = Registry::builtin();
    let name = |lang: &str| {
        registry
            .spec_for(lang)
            .map(|i| registry.specs[i].name.as_str())
    };
    assert_eq!(name("rust"), Some("rust-analyzer"));
    assert_eq!(name("typescriptreact"), Some("TypeScript"));
    assert_eq!(name("javascript"), Some("TypeScript"));
    assert_eq!(name("python"), Some("Pyright"));
    assert_eq!(name("go"), Some("gopls"));
    assert_eq!(name("objective-cpp"), Some("clangd"));
    assert_eq!(name("jsonc"), Some("JSON"));
    assert_eq!(name("plaintext"), None);
    assert_eq!(name("markdown"), None);
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nv-lsp-registry-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn write_program(dir: &std::path::Path, name: &str, executable: bool) {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, "#!/bin/sh\n").unwrap();
    let mode = if executable { 0o755 } else { 0o644 };
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn the_first_command_found_wins_and_programs_must_be_executable() {
    let a = scratch("a");
    let b = scratch("b");
    write_program(&a, "pyright-langserver", true);
    write_program(&a, "basedpyright-langserver", false);
    write_program(&b, "basedpyright-langserver", true);
    let registry = Registry::builtin();
    let spec = &registry.specs[registry.spec_for("python").unwrap()];

    let found = SearchPath::Dirs(vec![a.clone()]).resolve(spec).unwrap();
    assert_eq!(
        found,
        ServerCommand {
            program: a.join("pyright-langserver"),
            args: vec!["--stdio".into()],
        },
        "a non-executable file is skipped"
    );
    let found = SearchPath::Dirs(vec![a.clone(), b.clone()])
        .resolve(spec)
        .unwrap();
    assert_eq!(
        found.program,
        b.join("basedpyright-langserver"),
        "basedpyright first"
    );
    assert!(SearchPath::Dirs(vec![]).resolve(spec).is_none());
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn the_search_path_includes_install_folders_after_path() {
    let SearchPath::Dirs(dirs) = SearchPath::from_env() else {
        panic!("from_env searches folders");
    };
    assert!(dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
    assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));
    let unique: std::collections::HashSet<_> = dirs.iter().collect();
    assert_eq!(unique.len(), dirs.len(), "no folder twice");
}
