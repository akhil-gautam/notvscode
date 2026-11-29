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

#[test]
fn c_outline_lists_macros_types_functions_and_variables() {
    let src = "#define N 10\n#define SQ(x) ((x)*(x))\nstruct s { int a, b; };\nenum e { ONE, TWO };\ntypedef struct { int z; } T;\nint g = 1;\nint proto(int);\nstatic int f(const char *x) { int local = 0; return 0; }\n";
    assert_eq!(
        outline(src, "c"),
        "N:Constant\nSQ:Function\ns:Struct\n  a:Field\n  b:Field\ne:Enum\n  ONE:EnumMember\n  TWO:EnumMember\nT:Struct\n  z:Field\ng:Variable\nproto:Function\nf:Function\n"
    );
    let syms = symbols(src, "c");
    let f = syms.last().unwrap();
    assert_eq!(&src[f.selection_range.clone()], "f");
    assert!(src[f.range.clone()].starts_with("static int f("));
}

#[test]
fn cpp_outline_nests_namespaces_and_classes() {
    let src = "namespace n {\nclass A {\npublic:\n  A();\n  ~A();\n  int x;\n  void m() const {}\n};\n}\nvoid A::m() const {}\ntemplate <typename T> T id(T v) { return v; }\n";
    assert_eq!(
        outline(src, "cpp"),
        "n:Namespace\n  A:Class\n    A:Constructor\n    ~A:Method\n    x:Field\n    m:Method\nA::m:Method\nid:Function\n"
    );
    assert_eq!(
        outline(
            "namespace { int k; }\nstruct P { int q; void r(); };\n",
            "cpp"
        ),
        "(anonymous namespace):Namespace\n  k:Variable\nP:Struct\n  q:Field\n  r:Method\n"
    );
}

/// Review M2. A template member is still a member: the plan's mapping makes a
/// `template_declaration` the symbol of the declaration inside it, and in a class body that is
/// `Method`, or `Constructor` when it is named after the class. An out-of-class definition
/// named `A::A` is a constructor too (clangd, whose outline the plan copies, reports the
/// definition's own kind); `A::~A` and `A::m` stay `Method`.
#[test]
fn cpp_template_members_and_out_of_class_constructors() {
    let src = "class A {\n  template <typename T> void f(T t) {}\n  template <typename T> A(T t) {}\n  template <typename T> T g();\n};\nA::A() {}\nA::~A() {}\nvoid A::m() {}\ntemplate <typename T> B<T>::B() {}\nn::C::C() {}\n";
    assert_eq!(
        outline(src, "cpp"),
        "A:Class\n  f:Method\n  A:Constructor\n  g:Method\nA::A:Constructor\nA::~A:Method\nA::m:Method\nB<T>::B:Constructor\nn::C::C:Constructor\n"
    );
}

#[test]
fn ruby_outline_lists_classes_modules_and_methods() {
    let src = "module M\n  class A::B\n    X = 1\n    def m(a); end\n    def self.s; end\n  end\nend\ndef top; Y = 2; end\n";
    assert_eq!(
        outline(src, "ruby"),
        "M:Module\n  A::B:Class\n    X:Constant\n    m:Method\n    self.s:Method\ntop:Function\n"
    );
}
