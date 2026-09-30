use nv_syntax::{
    LanguageRegistry, Symbol, SymbolKind, SyntaxState, document_symbols, flatten,
    symbol_at_indices, symbol_indices_at, symbol_path_at,
};
use nv_text::Rope;

fn symbols(lang: &str, text: &str) -> Vec<Symbol> {
    let language = LanguageRegistry::builtin().by_id(lang).unwrap();
    let mut state = SyntaxState::new(language, &Rope::from_str(text));
    document_symbols(&mut state)
}

/// `name:Kind` per symbol, children indented by two spaces.
fn outline(symbols: &[Symbol]) -> String {
    flatten(symbols)
        .iter()
        .map(|f| {
            format!(
                "{}{}:{:?}\n",
                "  ".repeat(f.depth),
                f.symbol.name,
                f.symbol.kind
            )
        })
        .collect()
}

#[test]
fn rust_items_nest_with_rust_analyzer_kinds() {
    let src = r#"
mod net {
    pub struct Conn { addr: String, port: u16 }
    pub enum State { Open, Closed(u8) }
    pub trait Io { fn read(&self); type Item; }
    impl Io for Conn { fn read(&self) {} type Item = u8; }
    impl Conn { pub fn new() -> Self { fn helper() {} todo!() } }
    const MAX: usize = 3;
    static NAME: &str = "x";
    type Alias = u32;
    macro_rules! m { () => {} }
}
fn main() {}
"#;
    assert_eq!(
        outline(&symbols("rust", src)),
        "net:Module
  Conn:Struct
    addr:Field
    port:Field
  State:Enum
    Open:EnumMember
    Closed:EnumMember
  Io:Interface
    read:Method
    Item:TypeParameter
  impl Io for Conn:Object
    read:Method
    Item:TypeParameter
  impl Conn:Object
    new:Method
      helper:Function
  MAX:Constant
  NAME:Variable
  Alias:TypeParameter
  m:Function
main:Function
"
    );
}

#[test]
fn typescript_uses_the_navtree_kinds() {
    let src = r#"
export class Point {
  x: number;
  constructor(x: number) { this.x = x; }
  norm(): number { const inner = 1; return inner; }
}
interface Shape { area(): number; name: string }
enum Color { Red, Green = 2 }
type Id = string;
namespace NS { export function f() {} }
const handler = () => { function nested() {} };
let a = 1, b = 2;
"#;
    assert_eq!(
        outline(&symbols("typescript", src)),
        "Point:Class
  x:Property
  constructor:Constructor
  norm:Method
    inner:Variable
Shape:Interface
  area:Method
  name:Property
Color:Enum
  Red:EnumMember
  Green:EnumMember
Id:Variable
NS:Module
  f:Function
handler:Function
  nested:Function
a:Variable
b:Variable
"
    );
}

#[test]
fn javascript_and_python() {
    let js = "class A { #p = 1; m() {} }\nfunction g() {}\n";
    assert_eq!(
        outline(&symbols("javascript", js)),
        "A:Class\n  #p:Property\n  m:Method\ng:Function\n"
    );
    let py = "X = 1\nclass C:\n    def m(self):\n        y = 2\n\ndef f():\n    pass\n";
    assert_eq!(
        outline(&symbols("python", py)),
        "X:Variable\nC:Class\n  m:Method\nf:Function\n"
    );
}

#[test]
fn json_keys_by_value_type_with_details() {
    let src = r#"{ "name": "nv", "n": 1, "ok": true, "none": null, "list": [1, {"k": 2}], "obj": {}, " ": 0 }"#;
    let syms = symbols("json", src);
    assert_eq!(
        outline(&syms),
        "name:String
n:Number
ok:Boolean
none:Variable
list:Array
  0:Number
  1:Module
    k:Number
obj:Module
\" \":Number
"
    );
    assert_eq!(syms[0].detail.as_deref(), Some("nv"));
    assert_eq!(syms[5].detail.as_deref(), Some("{}"));
    assert_eq!(&src[syms[0].selection_range.clone()], "\"name\"");
}

#[test]
fn toml_tables_and_pairs() {
    let src = "title = \"x\"\n[package]\nname = \"nv\"\nversion = 1\n[[bin]]\npath = \"a\"\n";
    assert_eq!(
        outline(&symbols("toml", src)),
        "title:String\npackage:Module\n  name:String\n  version:Number\nbin:Array\n  path:String\n"
    );
}

#[test]
fn markdown_headings_become_sections() {
    let src = "# Title\n\ntext\n\n## Part one ##\n\nmore\n\nSetext\n------\n\n# Next\n";
    let syms = symbols("markdown", src);
    assert_eq!(
        outline(&syms),
        "# Title:String\n  ## Part one:String\n  ## Setext:String\n# Next:String\n"
    );
    // The section keeps its trailing blank line, not the line break before "# Next".
    assert_eq!(syms[0].range, 0..src.find("# Next").unwrap() - 1);
    // A closing `#` sequence needs a space before it (CommonMark): `C#` keeps its `#`.
    let src = "# C#\n\n# F# and C#\n\n# Issue #\n\n## Part ##  \n\n# ###\n";
    assert_eq!(
        outline(&symbols("markdown", src)),
        "# C#:String\n# F# and C#:String\n# Issue:String\n  ## Part:String\n# :String\n"
    );
}

#[test]
fn the_breadcrumb_path_is_the_chain_of_containing_symbols() {
    let src = "mod a {\n    struct S { f: u8 }\n    fn g() {}\n}\n";
    let syms = symbols("rust", src);
    let at = src.find("f: u8").unwrap();
    let path: Vec<&str> = symbol_path_at(&syms, at)
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(path, ["a", "S", "f"]);
    assert!(symbol_path_at(&syms, src.len()).is_empty());
    let g = src.find("g()").unwrap();
    assert_eq!(symbol_indices_at(&syms, g), [0, 1]);
    assert_eq!(
        symbol_at_indices(&syms, &[0, 1]).map(|s| s.name.as_str()),
        Some("g")
    );
    assert_eq!(symbol_at_indices(&syms, &[0, 5]), None);
    assert_eq!(symbol_at_indices(&syms, &[]), None);
    let flat = flatten(&syms);
    assert_eq!(flat[1].container, Some("a"));
    assert_eq!(SymbolKind::Struct as u8, 22);
    assert_eq!(SymbolKind::Struct.codicon(), "symbol-struct");
    assert_eq!(
        SymbolKind::Enum.color_key(),
        "symbolIcon.enumeratorForeground"
    );
}

#[test]
fn plain_or_broken_input_never_panics() {
    assert!(symbols("rust", "fn (").iter().all(|s| !s.name.is_empty()));
    assert!(symbols("json", "{\"a\": ").len() <= 1);
    assert!(symbols("markdown", "").is_empty());
}

/// Deeply nested input (minified expression chains, generated JSON) must not overflow the
/// stack: the walks stop at a depth cap. Runs on a small stack like a worker thread.
#[test]
fn deeply_nested_input_does_not_overflow_the_stack() {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            let deep_json = "[".repeat(5_000);
            symbols("json", &deep_json);
            let deep_json = format!("{}1{}", "{\"a\":".repeat(5_000), "}".repeat(5_000));
            symbols("json", &deep_json);
            let chain = format!(
                "x = {};\nfunction after() {{}}\n",
                vec!["1"; 20_000].join("+")
            );
            let js = symbols("javascript", &chain);
            assert!(js.iter().any(|s| s.name == "after"));
            let parens = format!("x = {}1{};", "(".repeat(30_000), ")".repeat(30_000));
            symbols("typescript", &parens);
            let nested_fns = "fn f() {".repeat(3_000) + &"}".repeat(3_000);
            symbols("rust", &nested_fns);
            let toml = format!("a = {}1{}", "{b = ".repeat(3_000), "}".repeat(3_000));
            symbols("toml", &toml);
            let python = (0..3_000)
                .map(|i| format!("{}def f{i}():\n", " ".repeat(i)))
                .collect::<String>()
                + &" ".repeat(3_000)
                + "pass\n";
            symbols("python", &python);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn lsp_symbol_kinds_are_one_more_than_vs_codes() {
    assert_eq!(SymbolKind::from_lsp(1), Some(SymbolKind::File));
    assert_eq!(SymbolKind::from_lsp(12), Some(SymbolKind::Function));
    assert_eq!(SymbolKind::from_lsp(26), Some(SymbolKind::TypeParameter));
    assert_eq!(SymbolKind::from_lsp(0), None);
    assert_eq!(SymbolKind::from_lsp(27), None);
    for (i, k) in SymbolKind::ALL.iter().enumerate() {
        assert_eq!(*k as usize, i);
    }
}
