//! `packaging/macos/Info.plist` (plan 7E Task 6, as pre-audit T6-01..T6-07 and AM-7E-C1-1
//! amend it): VS Code 1.143.0's document types and Kind names, the `notvscode` URL scheme with
//! role `Viewer`, and `LSHandlerRank` `Alternate` on every document type, so a bundle can never
//! become the default app for `.rs` or `.md`.
use std::path::Path;

const PLIST: &str = include_str!("../../../../packaging/macos/Info.plist");

/// A property list value (the subset Info.plist uses).
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Dict(Vec<(String, Value)>),
    Array(Vec<Value>),
    String(String),
    Bool(bool),
}

impl Value {
    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
    fn array(&self, key: &str) -> &[Value] {
        match self.get(key) {
            Some(Value::Array(items)) => items,
            _ => &[],
        }
    }
    fn strings(&self, key: &str) -> Vec<&str> {
        self.array(key)
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// The tags of the document, in order: `(name, closing, self_closing)` or text.
enum Token<'a> {
    Open(&'a str),
    Close(&'a str),
    Empty(&'a str),
    Text(&'a str),
}

fn tokens(xml: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let text = &rest[..lt];
        if !text.trim().is_empty() {
            out.push(Token::Text(text));
        }
        let gt = rest[lt..].find('>').expect("an unclosed tag") + lt;
        let tag = &rest[lt + 1..gt];
        if let Some(name) = tag.strip_prefix('/') {
            out.push(Token::Close(name));
        } else if let Some(name) = tag.strip_suffix('/') {
            out.push(Token::Empty(name));
        } else if !tag.starts_with('?') && !tag.starts_with('!') {
            out.push(Token::Open(tag.split_whitespace().next().unwrap()));
        }
        rest = &rest[gt + 1..];
    }
    assert!(rest.trim().is_empty(), "text after the last tag");
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn value(toks: &[Token<'_>], at: &mut usize) -> Value {
    let tok = &toks[*at];
    *at += 1;
    match tok {
        Token::Empty("true") => Value::Bool(true),
        Token::Empty("false") => Value::Bool(false),
        Token::Empty("string") => Value::String(String::new()),
        Token::Empty("array") => Value::Array(Vec::new()),
        Token::Empty("dict") => Value::Dict(Vec::new()),
        Token::Open("string") => {
            let text = match &toks[*at] {
                Token::Text(t) => {
                    *at += 1;
                    unescape(t)
                }
                _ => String::new(),
            };
            assert!(
                matches!(toks[*at], Token::Close("string")),
                "<string> not closed"
            );
            *at += 1;
            Value::String(text)
        }
        Token::Open("array") => {
            let mut items = Vec::new();
            while !matches!(toks[*at], Token::Close("array")) {
                items.push(value(toks, at));
            }
            *at += 1;
            Value::Array(items)
        }
        Token::Open("dict") => {
            let mut entries = Vec::new();
            while !matches!(toks[*at], Token::Close("dict")) {
                assert!(matches!(toks[*at], Token::Open("key")), "a dict holds keys");
                let Token::Text(key) = toks[*at + 1] else {
                    panic!("an empty <key>");
                };
                assert!(
                    matches!(toks[*at + 2], Token::Close("key")),
                    "<key> not closed"
                );
                *at += 3;
                let v = value(toks, at);
                entries.push((unescape(key), v));
            }
            *at += 1;
            Value::Dict(entries)
        }
        Token::Open(name) => panic!("unexpected <{name}>"),
        Token::Close(name) => panic!("unbalanced </{name}>"),
        Token::Empty(name) => panic!("unexpected <{name}/>"),
        Token::Text(t) => panic!("stray text {t:?}"),
    }
}

/// The plist's root dict; panics on unbalanced or unknown tags.
fn root() -> Value {
    let toks = tokens(PLIST);
    assert!(matches!(toks[0], Token::Open("plist")), "<plist> first");
    let mut at = 1;
    let root = value(&toks, &mut at);
    assert!(matches!(toks[at], Token::Close("plist")), "</plist> last");
    assert_eq!(at + 1, toks.len(), "nothing after </plist>");
    root
}

fn document_types() -> Vec<Value> {
    root().array("CFBundleDocumentTypes").to_vec()
}

#[test]
fn plist_is_balanced_xml() {
    let mut lines = PLIST.lines();
    assert_eq!(
        lines.next(),
        Some(r#"<?xml version="1.0" encoding="UTF-8"?>"#)
    );
    assert_eq!(
        lines.next(),
        Some(
            r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#
        )
    );
    assert!(matches!(root(), Value::Dict(_)));
}

#[test]
fn plist_has_the_required_keys() {
    let root = root();
    for (key, want) in [
        ("CFBundleDisplayName", "notvscode"),
        ("CFBundleName", "notvscode"),
        ("CFBundleExecutable", "notvscode"),
        ("CFBundleIdentifier", "dev.notvscode.app"),
        ("CFBundleIconFile", "notvscode.icns"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundleShortVersionString", "@VERSION@"),
        ("CFBundleVersion", "@BUILD@"),
        ("LSMinimumSystemVersion", "12.0"),
        (
            "LSApplicationCategoryType",
            "public.app-category.developer-tools",
        ),
    ] {
        assert_eq!(root.str(key), Some(want), "{key}");
    }
    for (key, want) in [
        ("NSHighResolutionCapable", true),
        ("NSSupportsAutomaticGraphicsSwitching", true),
        ("NSRequiresAquaSystemAppearance", false),
        ("NSQuitAlwaysKeepsWindows", false),
    ] {
        assert_eq!(root.get(key), Some(&Value::Bool(want)), "{key}");
    }
}

/// T6-05: none of Electron's keys.
#[test]
fn plist_has_no_electron_keys() {
    let root = root();
    for key in [
        "NSMainNibFile",
        "NSPrincipalClass",
        "LSEnvironment",
        "NSAppTransportSecurity",
        "ElectronAsarIntegrity",
        "NSCameraUsageDescription",
        "NSMicrophoneUsageDescription",
        "DTSDKName",
    ] {
        assert_eq!(root.get(key), None, "{key}");
    }
}

/// T6-02: one URL type, `notvscode`, role `Viewer` (VS Code's `vscode` entry has it).
#[test]
fn plist_registers_the_notvscode_scheme() {
    let urls = root().array("CFBundleURLTypes").to_vec();
    assert_eq!(urls.len(), 1);
    assert_eq!(urls[0].str("CFBundleURLName"), Some("notvscode"));
    assert_eq!(urls[0].str("CFBundleTypeRole"), Some("Viewer"));
    assert_eq!(urls[0].strings("CFBundleURLSchemes"), ["notvscode"]);
}

/// Built-in grammar extensions deliberately omitted from `packaging/macos/Info.plist` because
/// VS Code 1.143.0's own `/Applications/Visual Studio Code.app/Contents/Info.plist` omits them
/// (7A2 chunk 3 added these secondary extensions to the language registry, while VS Code's
/// `CFBundleDocumentTypes` keeps only the primary extensions):
///
/// Any other new grammar extension must be added to `packaging/macos/Info.plist`.
const VSCODE_PLIST_OMITTED_EXTENSIONS: &[&str] = &[
    // HTML (VS Code Info.plist `HTML document` declares htm, html, xhtml only)
    "xht",
    "volt",
    "ejs",
    "rhtml",
    // YAML (VS Code Info.plist `YAML document` omits these secondary extensions)
    "cff",
    "yaml-tmlanguage",
    "yaml-tmpreferences",
    "yaml-tmtheme",
    "winget",
    // Shell Script
    "bash_aliases",
    "ebuild",
    "eclass",
    "xprofile",
    "xsession",
    "xsessionrc",
    "zsh-theme",
    "fish",
    "ksh",
    "csh",
    "cshrc",
    "tcshrc",
    "yashrc",
    "yash_profile",
    // XML
    "xsd",
    "atom",
    "axml",
    "axaml",
    "bpmn",
    "cpt",
    "csl",
    "csproj.user",
    "dita",
    "ditamap",
    "ent",
    "mod",
    "dtml",
    "fsproj",
    "fxml",
    "iml",
    "isml",
    "jmx",
    "launch",
    "menu",
    "mxml",
    "nuspec",
    "opml",
    "owl",
    "proj",
    "props",
    "pt",
    "publishsettings",
    "pubxml",
    "pubxml.user",
    "rbxlx",
    "rbxmx",
    "rdf",
    "rng",
    "rss",
    "shproj",
    "slnx",
    "storyboard",
    "targets",
    "tld",
    "tmx",
    "vbproj",
    "vbproj.user",
    "vcxproj",
    "vcxproj.filters",
    "wixproj",
    "wsdl",
    "xbl",
    "xib",
    "xlf",
    "xliff",
    "xpdl",
    "xul",
    "xoml",
    // C
    "i",
    // C++
    "cppm",
    "ccm",
    "cxxm",
    "c++m",
    "ii",
    "ino",
    "inl",
    "ipp",
    "ixx",
    "mpp",
    "mxx",
    "tpp",
    "txx",
    "hpp.in",
    "h.in",
    // Ruby
    "rbx",
    "rjs",
    "rake",
    "ru",
    "podspec",
    "rbi",
];

/// A grammar added to the registry (7A-2) without a plist row fails here, except for the
/// named extensions VS Code 1.143.0's own Info.plist omits.
#[test]
fn plist_declares_every_builtin_extension() {
    let types = document_types();
    let declared: Vec<&str> = types
        .iter()
        .flat_map(|t| t.strings("CFBundleTypeExtensions"))
        .collect();
    for ext in VSCODE_PLIST_OMITTED_EXTENSIONS {
        assert!(
            !declared.contains(ext),
            "exempt extension .{ext} is declared in the plist; remove it from VSCODE_PLIST_OMITTED_EXTENSIONS"
        );
    }
    let registry = nv_syntax::LanguageRegistry::builtin();
    for language in registry.languages() {
        for ext in language.config.extensions {
            if VSCODE_PLIST_OMITTED_EXTENSIONS.contains(ext) {
                continue;
            }
            assert!(
                declared.contains(ext),
                "the plist does not declare .{ext} ({})",
                language.config.name
            );
        }
    }
}

#[test]
fn no_extension_is_declared_twice() {
    let types = document_types();
    let mut seen = std::collections::HashSet::new();
    for ext in types
        .iter()
        .flat_map(|t| t.strings("CFBundleTypeExtensions"))
    {
        assert!(seen.insert(ext.to_string()), ".{ext} twice");
    }
}

#[test]
fn plist_has_a_folder_type() {
    let types = document_types();
    let folder = types.last().expect("document types");
    assert_eq!(folder.str("CFBundleTypeName"), Some("Folder"));
    assert_eq!(folder.strings("LSItemContentTypes"), ["public.folder"]);
}

/// T6-01 and AM-7E-C1-1: VS Code's role and OS types, and `Alternate`, so the bundle is
/// offered in "Open With" and never takes a file type over.
#[test]
fn every_document_type_is_an_editor_at_alternate_rank() {
    let types = document_types();
    assert!(types.len() >= 65, "{} types", types.len());
    for t in &types {
        let name = t.str("CFBundleTypeName").expect("a name");
        assert_eq!(t.str("CFBundleTypeRole"), Some("Editor"), "{name}");
        assert_eq!(t.str("LSHandlerRank"), Some("Alternate"), "{name}");
        assert_eq!(
            t.strings("CFBundleTypeOSTypes"),
            ["TEXT", "utxt", "TUTX", "****"],
            "{name}"
        );
    }
}

/// T6-03: the name is what Finder shows as the file's Kind, so it is VS Code's, not the
/// status bar's.
#[test]
fn document_kinds_are_vscodes_names() {
    let types = document_types();
    let kind = |ext: &str| {
        types
            .iter()
            .find(|t| t.strings("CFBundleTypeExtensions").contains(&ext))
            .and_then(|t| t.str("CFBundleTypeName"))
            .unwrap_or_else(|| panic!(".{ext} is not declared"))
            .to_string()
    };
    for (ext, want) in [
        ("rs", "Rust source code"),
        ("md", "Markdown document"),
        ("markdown", "Markdown document"),
        ("json", "JSON document"),
        ("toml", "TOML document"),
        ("py", "Python script"),
        ("ts", "TypeScript file"),
        ("tsx", "React source code"),
        ("jsx", "React source code"),
        ("js", "Javascript file"),
        ("mjs", "Javascript file"),
        ("txt", "Plain Text File"),
        ("log", "Log file"),
        ("cfg", "Configuration file"),
        ("editorconfig", "Configuration file"),
        ("gitignore", "Git configuration file"),
        // Not in VS Code's list: `<name> document`.
        ("mts", "TypeScript document"),
        ("cts", "TypeScript document"),
        // VS Code's `<nameLong> document`.
        ("properties", "notvscode document"),
    ] {
        assert_eq!(kind(ext), want, ".{ext}");
    }
}

/// T6-07: the committed icons (`assets/icon/icon.swift` draws them) are square PNGs of the size
/// they are named for; `scripts/bundle.sh` scales the others from the 1024 px one.
#[test]
fn icons_are_square_pngs_of_their_size() {
    for size in [1024, 32, 16] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../../assets/icon/notvscode-{size}.png"));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "the PNG signature");
        assert_eq!(&bytes[12..16], b"IHDR");
        let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        assert_eq!((width, height), (size, size));
    }
}
