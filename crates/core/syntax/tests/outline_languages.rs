//! Outlines for the languages without a built-in VS Code language server: the tree-sitter
//! stand-in, shaped like gopls and jdtls (plan 7A2 Tasks 4–6).
use nv_syntax::{LanguageRegistry, Symbol, SyntaxState, document_symbols, flatten};
use nv_text::Rope;

fn symbols(text: &str, lang: &str) -> Vec<Symbol> {
    let language = LanguageRegistry::builtin().by_id(lang).unwrap();
    let mut state = SyntaxState::new(language, &Rope::from_str(text));
    document_symbols(&mut state)
}

fn outline(text: &str, lang: &str) -> String {
    flatten(&symbols(text, lang))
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
fn go_outline_lists_types_functions_methods_and_values() {
    let src = "package main\n\ntype S struct {\n\tA int\n\tB string\n}\n\ntype I interface {\n\tDo()\n}\n\ntype N int\n\nfunc (s *S) M() {}\n\nfunc f() {}\n\nconst C = 1\n\nvar v int\n";
    assert_eq!(
        outline(src, "go"),
        "S:Struct\n  A:Field\n  B:Field\nI:Interface\n  Do:Method\nN:Class\n(*S).M:Method\nf:Function\nC:Constant\nv:Variable\n"
    );
    // The selection is the name; the range the whole declaration.
    let syms = symbols(src, "go");
    let m = &syms[3];
    assert_eq!(&src[m.selection_range.clone()], "M");
    assert_eq!(&src[m.range.clone()], "func (s *S) M() {}");
}

#[test]
fn go_outline_splits_grouped_names() {
    assert_eq!(
        outline(
            "const (\n\tA = 1\n\tB = 2\n)\nvar x, y int\ntype T struct{ P, Q int }\n",
            "go"
        ),
        "A:Constant\nB:Constant\nx:Variable\ny:Variable\nT:Struct\n  P:Field\n  Q:Field\n"
    );
    // Locals in a function body are not listed.
    assert_eq!(
        outline("func f() {\n\tvar a int\n\tconst b = 1\n}\n", "go"),
        "f:Function\n"
    );
}

#[test]
fn java_outline_lists_members_like_jdtls() {
    let src = "package p;\npublic class A extends B {\n  private int x, y;\n  public A() {}\n  public void m(String s, int[] n) {}\n  static class N {}\n  enum E { ONE, TWO }\n  interface I { void f(); }\n}\n";
    assert_eq!(
        outline(src, "java"),
        "A:Class\n  x:Field\n  y:Field\n  A():Constructor\n  m(String, int[]):Method\n  N:Class\n  E:Enum\n    ONE:EnumMember\n    TWO:EnumMember\n  I:Interface\n    f():Method\n"
    );
    assert_eq!(
        outline(
            "class V { void v(String... a) {} void w(int n[]) { int local = 1; } }\nrecord R(int a) {}\n",
            "java"
        ),
        "V:Class\n  v(String...):Method\n  w(int[]):Method\nR:Struct\n"
    );
}
