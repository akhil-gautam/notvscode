//! Document symbols (outline, breadcrumbs, Go to Symbol) from the syntax tree, shaped like
//! the providers VS Code uses: TypeScript's navtree kinds for JS/TS, rust-analyzer's for Rust,
//! the JSON, Markdown and CSS language services for JSON, Markdown and CSS.
use crate::SyntaxState;
use nv_text::Rope;
use std::ops::Range;
use tree_sitter::Node;

/// VS Code `SymbolKind`, same order and values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum SymbolKind {
    File = 0,
    Module,
    Namespace,
    Package,
    Class,
    Method,
    Property,
    Field,
    Constructor,
    Enum,
    Interface,
    Function,
    Variable,
    Constant,
    String,
    Number,
    Boolean,
    Array,
    Object,
    Key,
    Null,
    EnumMember,
    Struct,
    Event,
    Operator,
    TypeParameter,
}

impl SymbolKind {
    /// Every kind, by its value.
    pub const ALL: [SymbolKind; 26] = {
        use SymbolKind::*;
        [
            File,
            Module,
            Namespace,
            Package,
            Class,
            Method,
            Property,
            Field,
            Constructor,
            Enum,
            Interface,
            Function,
            Variable,
            Constant,
            String,
            Number,
            Boolean,
            Array,
            Object,
            Key,
            Null,
            EnumMember,
            Struct,
            Event,
            Operator,
            TypeParameter,
        ]
    };

    /// The kind of an LSP `SymbolKind` number (1 is `File`; VS Code's are one less).
    pub fn from_lsp(n: u32) -> Option<SymbolKind> {
        Self::ALL.get(n.checked_sub(1)? as usize).copied()
    }

    /// The `symbol-*` codicon.
    pub fn codicon(self) -> &'static str {
        use SymbolKind::*;
        match self {
            File => "symbol-file",
            Module => "symbol-module",
            Namespace => "symbol-namespace",
            Package => "symbol-package",
            Class => "symbol-class",
            Method => "symbol-method",
            Property => "symbol-property",
            Field => "symbol-field",
            Constructor => "symbol-constructor",
            Enum => "symbol-enum",
            Interface => "symbol-interface",
            Function => "symbol-function",
            Variable => "symbol-variable",
            Constant => "symbol-constant",
            String => "symbol-string",
            Number => "symbol-number",
            Boolean => "symbol-boolean",
            Array => "symbol-array",
            Object => "symbol-object",
            Key => "symbol-key",
            Null => "symbol-null",
            EnumMember => "symbol-enum-member",
            Struct => "symbol-struct",
            Event => "symbol-event",
            Operator => "symbol-operator",
            TypeParameter => "symbol-type-parameter",
        }
    }

    /// The icon's theme color (`symbolIcon.*Foreground`).
    pub fn color_key(self) -> &'static str {
        use SymbolKind::*;
        match self {
            File => "symbolIcon.fileForeground",
            Module => "symbolIcon.moduleForeground",
            Namespace => "symbolIcon.namespaceForeground",
            Package => "symbolIcon.packageForeground",
            Class => "symbolIcon.classForeground",
            Method => "symbolIcon.methodForeground",
            Property => "symbolIcon.propertyForeground",
            Field => "symbolIcon.fieldForeground",
            Constructor => "symbolIcon.constructorForeground",
            Enum => "symbolIcon.enumeratorForeground",
            Interface => "symbolIcon.interfaceForeground",
            Function => "symbolIcon.functionForeground",
            Variable => "symbolIcon.variableForeground",
            Constant => "symbolIcon.constantForeground",
            String => "symbolIcon.stringForeground",
            Number => "symbolIcon.numberForeground",
            Boolean => "symbolIcon.booleanForeground",
            Array => "symbolIcon.arrayForeground",
            Object => "symbolIcon.objectForeground",
            Key => "symbolIcon.keyForeground",
            Null => "symbolIcon.nullForeground",
            EnumMember => "symbolIcon.enumeratorMemberForeground",
            Struct => "symbolIcon.structForeground",
            Event => "symbolIcon.eventForeground",
            Operator => "symbolIcon.operatorForeground",
            TypeParameter => "symbolIcon.typeParameterForeground",
        }
    }

    /// The kind's name (`SymbolKinds.toString`, the outline row's tooltip `{name} ({kind})`).
    pub fn label(self) -> &'static str {
        use SymbolKind::*;
        match self {
            File => "file",
            Module => "module",
            Namespace => "namespace",
            Package => "package",
            Class => "class",
            Method => "method",
            Property => "property",
            Field => "field",
            Constructor => "constructor",
            Enum => "enumeration",
            Interface => "interface",
            Function => "function",
            Variable => "variable",
            Constant => "constant",
            String => "string",
            Number => "number",
            Boolean => "boolean",
            Array => "array",
            Object => "object",
            Key => "key",
            Null => "null",
            EnumMember => "enumeration member",
            Struct => "struct",
            Event => "event",
            Operator => "operator",
            TypeParameter => "type parameter",
        }
    }

    /// Go to Symbol by Category (`@:`) group label; `{0}` is the count.
    pub fn group_label(self) -> &'static str {
        use SymbolKind::*;
        match self {
            File => "files ({0})",
            Module => "modules ({0})",
            Namespace => "namespaces ({0})",
            Package => "packages ({0})",
            Class => "classes ({0})",
            Method => "methods ({0})",
            Property => "properties ({0})",
            Field => "fields ({0})",
            Constructor => "constructors ({0})",
            Enum => "enumerations ({0})",
            Interface => "interfaces ({0})",
            Function => "functions ({0})",
            Variable => "variables ({0})",
            Constant => "constants ({0})",
            String => "strings ({0})",
            Number => "numbers ({0})",
            Boolean => "booleans ({0})",
            Array => "arrays ({0})",
            Object => "objects ({0})",
            Key => "keys ({0})",
            Null => "symbols ({0})",
            EnumMember => "enumeration members ({0})",
            Struct => "structs ({0})",
            Event => "events ({0})",
            Operator => "operators ({0})",
            TypeParameter => "type parameters ({0})",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// Shown after the name (JSON scalar values).
    pub detail: Option<String>,
    pub kind: SymbolKind,
    /// The whole declaration.
    pub range: Range<usize>,
    /// The name; Go to Symbol selects it.
    pub selection_range: Range<usize>,
    pub children: Vec<Symbol>,
    /// The server tagged it deprecated (`SymbolTag.Deprecated`): drawn struck through.
    pub deprecated: bool,
}

/// A symbol in document order with its parent's name (Go to Symbol's description).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatSymbol<'a> {
    pub symbol: &'a Symbol,
    pub container: Option<&'a str>,
    pub depth: usize,
}

/// Symbols of the whole document; empty for languages without an outline or no tree.
pub fn document_symbols(state: &mut SyntaxState) -> Vec<Symbol> {
    let id = state.language().config.id;
    let rope = state.rope().clone();
    match state.tree() {
        Some(tree) => symbols_of(id, &rope, tree),
        None => Vec::new(),
    }
}

/// The outline of `rope`, whose syntax tree is `tree`, in language `id`.
pub(crate) fn symbols_of(id: &'static str, rope: &Rope, tree: &tree_sitter::Tree) -> Vec<Symbol> {
    let cx = Cx { rope, id };
    let mut out = Vec::new();
    let root = tree.root_node();
    match id {
        "json" => json_children(&cx, root, 0, &mut out),
        "toml" => toml_symbols(&cx, root, &mut out),
        "markdown" => markdown_symbols(&cx, root, &mut out),
        "css" => css_symbols(&cx, root, &mut out),
        "rust" | "typescript" | "typescriptreact" | "javascript" | "javascriptreact" | "python"
        | "go" | "java" | "c" | "cpp" | "ruby" => walk(&cx, root, None, 0, &mut out),
        _ => {}
    }
    out
}

/// The symbols containing `offset`, outermost first (the breadcrumbs).
pub fn symbol_path_at(symbols: &[Symbol], offset: usize) -> Vec<&Symbol> {
    let mut path = Vec::new();
    let mut level = symbols;
    while let Some(s) = level
        .iter()
        .find(|s| s.range.start <= offset && offset <= s.range.end)
    {
        path.push(s);
        level = &s.children;
    }
    path
}

/// [`symbol_path_at`] as indices: the child index at each level, outermost first.
pub fn symbol_indices_at(symbols: &[Symbol], offset: usize) -> Vec<usize> {
    let mut path = Vec::new();
    let mut level = symbols;
    while let Some(i) = level
        .iter()
        .position(|s| s.range.start <= offset && offset <= s.range.end)
    {
        path.push(i);
        level = &level[i].children;
    }
    path
}

/// The symbol at an index path (as [`symbol_indices_at`] returns it).
pub fn symbol_at_indices<'a>(symbols: &'a [Symbol], path: &[usize]) -> Option<&'a Symbol> {
    let (&first, rest) = path.split_first()?;
    let mut s = symbols.get(first)?;
    for &i in rest {
        s = s.children.get(i)?;
    }
    Some(s)
}

/// Every symbol, depth first in document order.
pub fn flatten(symbols: &[Symbol]) -> Vec<FlatSymbol<'_>> {
    fn go<'a>(
        level: &'a [Symbol],
        container: Option<&'a str>,
        depth: usize,
        out: &mut Vec<FlatSymbol<'a>>,
    ) {
        for s in level {
            out.push(FlatSymbol {
                symbol: s,
                container,
                depth,
            });
            go(&s.children, Some(&s.name), depth + 1, out);
        }
    }
    let mut out = Vec::new();
    go(symbols, None, 0, &mut out);
    out
}

/// How deep the walks descend into the tree. Deeper nodes (a minified `1+1+…` chain,
/// generated JSON) are left out of the outline rather than overflowing the stack; VS Code's
/// providers bound their walks too.
const MAX_DEPTH: usize = 256;

struct Cx<'a> {
    rope: &'a Rope,
    id: &'static str,
}

impl Cx<'_> {
    fn text(&self, node: Node) -> String {
        self.rope.slice(node.byte_range()).into_owned()
    }
}

fn symbol(kind: SymbolKind, name: String, node: Node, name_node: Node) -> Symbol {
    Symbol {
        name,
        detail: None,
        kind,
        range: node.byte_range(),
        selection_range: name_node.byte_range(),
        children: Vec::new(),
        deprecated: false,
    }
}

fn named(cx: &Cx, kind: SymbolKind, node: Node, field: &str) -> Option<Symbol> {
    let name = node.child_by_field_name(field)?;
    Some(symbol(kind, cx.text(name), node, name))
}

/// Recursive walk for code languages: a declaration becomes a symbol whose children are
/// the declarations inside it; other nodes are transparent.
fn walk(cx: &Cx, node: Node, parent: Option<SymbolKind>, depth: usize, out: &mut Vec<Symbol>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let found = match cx.id {
            "rust" => rust_symbol(cx, child, parent),
            "python" => python_symbol(cx, child, parent),
            "go" => go_symbol(cx, child),
            "java" => java_symbol(cx, child),
            "c" => c_symbol(cx, child, false),
            "cpp" => c_symbol(cx, child, true),
            "ruby" => ruby_symbol(cx, child, parent),
            _ => js_symbol(cx, child, parent, depth),
        };
        match found {
            Some(Found::Symbol(mut s)) => {
                walk(cx, child, Some(s.kind), depth + 1, &mut s.children);
                out.push(s);
            }
            Some(Found::Many(many)) => out.extend(many),
            None => walk(cx, child, parent, depth + 1, out),
        }
    }
}

enum Found {
    Symbol(Symbol),
    /// Several symbols from one node (`const a = 1, b = 2`), children already walked.
    Many(Vec<Symbol>),
}

fn rust_symbol(cx: &Cx, node: Node, parent: Option<SymbolKind>) -> Option<Found> {
    use SymbolKind::*;
    let s = match node.kind() {
        "function_item" | "function_signature_item" => {
            let kind = if matches!(parent, Some(Object | Interface)) {
                Method
            } else {
                Function
            };
            named(cx, kind, node, "name")
        }
        "struct_item" | "union_item" => named(cx, Struct, node, "name"),
        "enum_item" => named(cx, Enum, node, "name"),
        "enum_variant" => named(cx, EnumMember, node, "name"),
        "field_declaration" => named(cx, Field, node, "name"),
        "trait_item" => named(cx, Interface, node, "name"),
        "mod_item" => named(cx, Module, node, "name"),
        "const_item" => named(cx, Constant, node, "name"),
        "static_item" => named(cx, Variable, node, "name"),
        "type_item" | "associated_type" => named(cx, TypeParameter, node, "name"),
        "macro_definition" => named(cx, Function, node, "name"),
        "impl_item" => {
            let ty = node.child_by_field_name("type")?;
            let name = match node.child_by_field_name("trait") {
                Some(tr) => format!("impl {} for {}", cx.text(tr), cx.text(ty)),
                None => format!("impl {}", cx.text(ty)),
            };
            Some(symbol(Object, name, node, ty))
        }
        _ => None,
    };
    s.map(Found::Symbol)
}

/// Go, shaped like gopls: types (struct fields and interface methods as children), functions,
/// methods named `(Receiver).Name`, and every const and var name. Function bodies are not
/// walked (gopls lists no locals).
fn go_symbol(cx: &Cx, node: Node) -> Option<Found> {
    use SymbolKind::*;
    let names = |kind: SymbolKind, name_kind: &str| {
        let mut cursor = node.walk();
        let many: Vec<Symbol> = node
            .named_children(&mut cursor)
            .filter(|n| n.kind() == name_kind)
            .map(|n| symbol(kind, cx.text(n), node, n))
            .collect();
        Some(Found::Many(many))
    };
    match node.kind() {
        "type_spec" | "type_alias" => {
            let kind = match node.child_by_field_name("type").map(|t| t.kind()) {
                Some("struct_type") => Struct,
                Some("interface_type") => Interface,
                _ => Class,
            };
            named(cx, kind, node, "name").map(Found::Symbol)
        }
        "field_declaration" => names(Field, "field_identifier"),
        "method_elem" => named(cx, Method, node, "name").map(|s| Found::Many(vec![s])),
        "function_declaration" => named(cx, Function, node, "name").map(|s| Found::Many(vec![s])),
        "method_declaration" => {
            let name = node.child_by_field_name("name")?;
            let receiver = node
                .child_by_field_name("receiver")?
                .named_children(&mut node.walk())
                .find(|n| n.kind() == "parameter_declaration")
                .and_then(|p| p.child_by_field_name("type"))
                .map(|t| cx.text(t))
                .unwrap_or_default();
            let label = format!("({receiver}).{}", cx.text(name));
            Some(Found::Many(vec![symbol(Method, label, node, name)]))
        }
        "const_spec" => names(Constant, "identifier"),
        "var_spec" => names(Variable, "identifier"),
        // Local declarations stay out of the outline.
        "block" => Some(Found::Many(Vec::new())),
        _ => None,
    }
}

/// Java, shaped like jdtls: types nest; fields one per declarator; methods and constructors
/// named with their parameter types (`m(String, int[])`, `v(String...)`); bodies not walked.
fn java_symbol(cx: &Cx, node: Node) -> Option<Found> {
    use SymbolKind::*;
    let callable = |kind: SymbolKind| {
        let name = node.child_by_field_name("name")?;
        let mut types = Vec::new();
        if let Some(params) = node.child_by_field_name("parameters") {
            let mut cursor = params.walk();
            for p in params.named_children(&mut cursor) {
                match p.kind() {
                    "formal_parameter" | "receiver_parameter" => {
                        if let Some(t) = p.child_by_field_name("type") {
                            types.push(java_param_type(cx, p, t));
                        }
                    }
                    "spread_parameter" => {
                        let mut c = p.walk();
                        if let Some(t) = p
                            .named_children(&mut c)
                            .find(|n| n.kind() != "modifiers" && n.kind() != "variable_declarator")
                        {
                            types.push(format!("{}...", cx.text(t)));
                        }
                    }
                    _ => {}
                }
            }
        }
        let label = format!("{}({})", cx.text(name), types.join(", "));
        Some(Found::Many(vec![symbol(kind, label, node, name)]))
    };
    match node.kind() {
        "class_declaration" => named(cx, Class, node, "name").map(Found::Symbol),
        "record_declaration" => named(cx, Struct, node, "name").map(Found::Symbol),
        "interface_declaration" | "annotation_type_declaration" => {
            named(cx, Interface, node, "name").map(Found::Symbol)
        }
        "enum_declaration" => named(cx, Enum, node, "name").map(Found::Symbol),
        "enum_constant" => named(cx, EnumMember, node, "name").map(|s| Found::Many(vec![s])),
        "field_declaration" | "constant_declaration" => {
            let mut cursor = node.walk();
            let many = node
                .children_by_field_name("declarator", &mut cursor)
                .filter_map(|d| {
                    let name = d.child_by_field_name("name")?;
                    Some(symbol(Field, cx.text(name), node, name))
                })
                .collect();
            Some(Found::Many(many))
        }
        "method_declaration" | "annotation_type_element_declaration" => callable(Method),
        "constructor_declaration" | "compact_constructor_declaration" => callable(Constructor),
        "block" | "constructor_body" => Some(Found::Many(Vec::new())),
        _ => None,
    }
}

/// A parameter's type as written, with C-style array brackets on the name (`int n[]`) moved
/// onto the type.
fn java_param_type(cx: &Cx, param: Node, ty: Node) -> String {
    let dims = param
        .child_by_field_name("dimensions")
        .map(|d| cx.text(d))
        .unwrap_or_default();
    format!("{}{}", cx.text(ty), dims)
}

/// C and C++, shaped like clangd: macros, types with their fields or enumerators, functions,
/// prototypes and file-scope variables; in C++ also namespaces and classes whose member
/// functions are methods (constructors when named after the class), and `A::m` definitions
/// as methods. Function bodies are not walked.
fn c_symbol(cx: &Cx, node: Node, cpp: bool) -> Option<Found> {
    use SymbolKind::*;
    let one = |s: Symbol| Some(Found::Many(vec![s]));
    match node.kind() {
        "preproc_def" => one(named(cx, Constant, node, "name")?),
        "preproc_function_def" => one(named(cx, Function, node, "name")?),
        "function_definition" => {
            let (name, kind) = c_function_name(cx, node, cpp)?;
            one(symbol(kind, cx.text(name), node, name))
        }
        "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier" => {
            c_type(cx, node, None).map(|s| Found::Many(vec![s]))
        }
        "type_definition" => {
            let name = c_leaf(node.child_by_field_name("declarator")?)?;
            let ty = node.child_by_field_name("type");
            let s = match ty.and_then(|t| c_type(cx, t, Some((node, name)))) {
                Some(s) => s,
                None => symbol(Class, cx.text(name), node, name),
            };
            one(s)
        }
        "declaration" | "field_declaration" => {
            let mut many = Vec::new();
            if let Some(s) = node
                .child_by_field_name("type")
                .and_then(|t| c_type(cx, t, None))
            {
                many.push(s);
            }
            let in_class = cpp && c_class_name(cx, node).is_some();
            let mut cursor = node.walk();
            for d in node.children_by_field_name("declarator", &mut cursor) {
                let Some(name) = c_leaf(d) else { continue };
                let kind = if c_is_function(d) {
                    if in_class {
                        c_member_kind(cx, node, name)
                    } else {
                        c_free_function_kind(cx, name)
                    }
                } else if node.kind() == "field_declaration" || in_class {
                    Field
                } else {
                    // File or namespace scope: function bodies are not walked.
                    Variable
                };
                many.push(symbol(kind, cx.text(name), node, name));
            }
            Some(Found::Many(many))
        }
        "enumerator" => one(named(cx, EnumMember, node, "name")?),
        "namespace_definition" if cpp => {
            let s = match node.child_by_field_name("name") {
                Some(name) => symbol(Namespace, cx.text(name), node, name),
                None => {
                    let start = node.start_byte();
                    Symbol {
                        selection_range: start..start,
                        ..symbol(Namespace, "(anonymous namespace)".into(), node, node)
                    }
                }
            };
            Some(Found::Symbol(s))
        }
        "compound_statement" => Some(Found::Many(Vec::new())),
        _ => None,
    }
}

/// A struct, union, enum or class with a body, as a symbol whose children are its members.
/// `typedef_name` names an anonymous body after the typedef (`typedef struct { … } T;`).
fn c_type(cx: &Cx, ty: Node, typedef_name: Option<(Node, Node)>) -> Option<Symbol> {
    use SymbolKind::*;
    let body = ty.child_by_field_name("body")?;
    let kind = match ty.kind() {
        "struct_specifier" | "union_specifier" => Struct,
        "enum_specifier" => Enum,
        "class_specifier" => Class,
        _ => return None,
    };
    let mut s = match (typedef_name, ty.child_by_field_name("name")) {
        (Some((decl, name)), _) => symbol(kind, cx.text(name), decl, name),
        (None, Some(name)) => symbol(kind, cx.text(name), ty, name),
        (None, None) => return None,
    };
    walk(cx, body, Some(kind), 1, &mut s.children);
    Some(s)
}

/// The function's name node, following `declarator` fields, and its kind.
fn c_function_name<'t>(cx: &Cx, node: Node<'t>, cpp: bool) -> Option<(Node<'t>, SymbolKind)> {
    let name = c_leaf(node.child_by_field_name("declarator")?)?;
    let kind = if cpp && c_class_name(cx, node).is_some() {
        c_member_kind(cx, node, name)
    } else {
        c_free_function_kind(cx, name)
    };
    Some((name, kind))
}

/// A function outside a class body: `Function`, or for a qualified name (`A::m`, an
/// out-of-class member) `Method`, and `Constructor` when it is named after its own class
/// (`A::A`, `n::A::A`, `A<T>::A`), the kind clangd gives a constructor's definition.
fn c_free_function_kind(cx: &Cx, name: Node) -> SymbolKind {
    if name.kind() != "qualified_identifier" {
        SymbolKind::Function
    } else if c_names_its_class(cx, name) {
        SymbolKind::Constructor
    } else {
        SymbolKind::Method
    }
}

/// Whether a `qualified_identifier`'s last name is its innermost scope's name: `A::A`, and
/// through nesting `n::A::A` and a template scope `A<T>::A`. A destructor (`A::~A`) is not.
fn c_names_its_class(cx: &Cx, mut q: Node) -> bool {
    for _ in 0..MAX_DEPTH {
        let Some(name) = q.child_by_field_name("name") else {
            return false;
        };
        if name.kind() == "qualified_identifier" {
            q = name;
            continue;
        }
        let Some(scope) = q.child_by_field_name("scope") else {
            return false;
        };
        let scope = match scope.kind() {
            "template_type" => match scope.child_by_field_name("name") {
                Some(n) => n,
                None => return false,
            },
            _ => scope,
        };
        return name.kind() == "identifier" && cx.text(scope) == cx.text(name);
    }
    false
}

/// Follows `declarator` fields through pointer, reference, array, function and parenthesized
/// declarators to the name.
fn c_leaf(mut d: Node) -> Option<Node> {
    for _ in 0..MAX_DEPTH {
        match d.kind() {
            "identifier"
            | "field_identifier"
            | "type_identifier"
            | "qualified_identifier"
            | "destructor_name"
            | "operator_name"
            | "primitive_type" => return Some(d),
            _ => {
                d = d
                    .child_by_field_name("declarator")
                    .or_else(|| d.named_child(0))?;
            }
        }
    }
    None
}

/// Whether a declarator declares a function (its chain reaches a function declarator).
fn c_is_function(mut d: Node) -> bool {
    for _ in 0..MAX_DEPTH {
        if d.kind() == "function_declarator" {
            return true;
        }
        match d.child_by_field_name("declarator") {
            Some(next) => d = next,
            None => return false,
        }
    }
    false
}

/// The name of the class or struct whose body directly holds `member`, looking through
/// `template <…>` (a `template_declaration` is the symbol of the declaration inside it, so a
/// template member is still a member).
fn c_class_name(cx: &Cx, member: Node) -> Option<String> {
    let mut parent = member.parent();
    for _ in 0..MAX_DEPTH {
        match parent {
            Some(p) if p.kind() == "template_declaration" => parent = p.parent(),
            _ => break,
        }
    }
    let list = parent.filter(|p| p.kind() == "field_declaration_list")?;
    let class = list.parent()?;
    matches!(class.kind(), "class_specifier" | "struct_specifier")
        .then(|| class.child_by_field_name("name").map(|n| cx.text(n)))
        .flatten()
}

fn c_member_kind(cx: &Cx, member: Node, name: Node) -> SymbolKind {
    if c_class_name(cx, member).is_some_and(|c| c == cx.text(name)) {
        SymbolKind::Constructor
    } else {
        SymbolKind::Method
    }
}

/// Ruby, shaped like Solargraph: classes (named as written, `A::B` whole), modules, methods
/// (functions at the top level), singleton methods named `self.name`, and constant
/// assignments. Method bodies are not walked.
fn ruby_symbol(cx: &Cx, node: Node, parent: Option<SymbolKind>) -> Option<Found> {
    use SymbolKind::*;
    match node.kind() {
        "class" | "singleton_class" => named(cx, Class, node, "name").map(Found::Symbol),
        "module" => named(cx, Module, node, "name").map(Found::Symbol),
        "method" => {
            let kind = if parent.is_some() { Method } else { Function };
            named(cx, kind, node, "name").map(|s| Found::Many(vec![s]))
        }
        "singleton_method" => {
            let name = node.child_by_field_name("name")?;
            let object = node.child_by_field_name("object")?;
            let label = format!("{}.{}", cx.text(object), cx.text(name));
            Some(Found::Many(vec![symbol(Method, label, node, name)]))
        }
        "assignment" => {
            let left = node
                .child_by_field_name("left")
                .filter(|l| l.kind() == "constant")?;
            Some(Found::Many(vec![symbol(
                Constant,
                cx.text(left),
                node,
                left,
            )]))
        }
        _ => None,
    }
}

fn python_symbol(cx: &Cx, node: Node, parent: Option<SymbolKind>) -> Option<Found> {
    use SymbolKind::*;
    let s = match node.kind() {
        "class_definition" => named(cx, Class, node, "name"),
        "function_definition" => {
            let kind = if parent == Some(Class) {
                Method
            } else {
                Function
            };
            named(cx, kind, node, "name")
        }
        "expression_statement" if parent.is_none() && node.parent()?.kind() == "module" => {
            let assign = node.named_child(0).filter(|n| n.kind() == "assignment")?;
            let left = assign
                .child_by_field_name("left")
                .filter(|n| n.kind() == "identifier")?;
            Some(symbol(Variable, cx.text(left), node, left))
        }
        _ => None,
    };
    s.map(Found::Symbol)
}

fn js_symbol(cx: &Cx, node: Node, parent: Option<SymbolKind>, depth: usize) -> Option<Found> {
    use SymbolKind::*;
    let s = match node.kind() {
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            named(cx, Function, node, "name")
        }
        "class_declaration" | "abstract_class_declaration" | "class" => {
            named(cx, Class, node, "name")
        }
        "method_definition" | "method_signature" | "abstract_method_signature" => {
            let name = node.child_by_field_name("name")?;
            let text = cx.text(name);
            let kind = if text == "constructor" && parent == Some(Class) {
                Constructor
            } else {
                Method
            };
            Some(symbol(kind, text, node, name))
        }
        "public_field_definition" | "property_signature" => named(cx, Property, node, "name"),
        "field_definition" => named(cx, Property, node, "property"),
        "interface_declaration" => named(cx, Interface, node, "name"),
        "enum_declaration" => named(cx, Enum, node, "name"),
        "property_identifier" if node.parent()?.kind() == "enum_body" => {
            Some(symbol(EnumMember, cx.text(node), node, node))
        }
        "enum_assignment" => named(cx, EnumMember, node, "name"),
        "type_alias_declaration" => named(cx, Variable, node, "name"),
        "internal_module" | "module" => named(cx, Module, node, "name"),
        "lexical_declaration" | "variable_declaration" => {
            let mut many = Vec::new();
            let mut cursor = node.walk();
            for decl in node.named_children(&mut cursor) {
                if decl.kind() != "variable_declarator" {
                    continue;
                }
                let Some(name) = decl.child_by_field_name("name") else {
                    continue;
                };
                if name.kind() != "identifier" {
                    continue;
                }
                let value = decl.child_by_field_name("value");
                let kind = match value.map(|v| v.kind()) {
                    Some("arrow_function" | "function_expression" | "function") => Function,
                    Some("class") => Class,
                    _ => Variable,
                };
                let mut s = symbol(kind, cx.text(name), decl, name);
                if let Some(v) = value {
                    walk_value(cx, v, kind, depth + 1, &mut s.children);
                }
                many.push(s);
            }
            return Some(Found::Many(many));
        }
        _ => None,
    };
    s.map(Found::Symbol)
}

/// A variable's initializer: the declarations inside a function or class value.
fn walk_value(cx: &Cx, value: Node, kind: SymbolKind, depth: usize, out: &mut Vec<Symbol>) {
    if matches!(kind, SymbolKind::Function | SymbolKind::Class) {
        walk(cx, value, Some(kind), depth, out);
    }
}

// ---- JSON -------------------------------------------------------------------------------

fn json_kind(value: Node) -> SymbolKind {
    match value.kind() {
        "object" => SymbolKind::Module,
        "string" => SymbolKind::String,
        "number" => SymbolKind::Number,
        "array" => SymbolKind::Array,
        "true" | "false" => SymbolKind::Boolean,
        _ => SymbolKind::Variable,
    }
}

fn json_string(cx: &Cx, node: Node) -> String {
    let mut cursor = node.walk();
    let inner: String = node
        .named_children(&mut cursor)
        .map(|c| cx.text(c))
        .collect();
    inner
}

/// VS Code `getKeyLabel`: newlines become ↵; a blank key is shown quoted.
fn json_key_label(key: &str) -> String {
    let key = key.replace('\n', "\u{21B5}");
    if key.trim().is_empty() {
        format!("\"{key}\"")
    } else {
        key
    }
}

fn json_detail(cx: &Cx, value: Node) -> Option<String> {
    match value.kind() {
        "string" => Some(json_string(cx, value)),
        "number" | "true" | "false" | "null" => Some(cx.text(value)),
        "array" if value.named_child_count() == 0 => Some("[]".to_string()),
        "object" if value.named_child_count() == 0 => Some("{}".to_string()),
        _ => None,
    }
}

/// Symbols for the members of an object or the items of an array (named by index).
fn json_children(cx: &Cx, node: Node, depth: usize, out: &mut Vec<Symbol>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match (node.kind(), child.kind()) {
            ("document", "object" | "array") => json_children(cx, child, depth + 1, out),
            ("object", "pair") => {
                let (Some(key), Some(value)) = (
                    child.child_by_field_name("key"),
                    child.child_by_field_name("value"),
                ) else {
                    continue;
                };
                let mut s = symbol(
                    json_kind(value),
                    json_key_label(&json_string(cx, key)),
                    child,
                    key,
                );
                s.detail = json_detail(cx, value);
                json_children(cx, value, depth + 1, &mut s.children);
                out.push(s);
            }
            ("array", _) if !child.is_extra() => {
                let mut s = symbol(json_kind(child), out.len().to_string(), child, child);
                s.detail = json_detail(cx, child);
                json_children(cx, child, depth + 1, &mut s.children);
                out.push(s);
            }
            _ => {}
        }
    }
}

// ---- TOML -------------------------------------------------------------------------------

fn toml_kind(value: Node) -> SymbolKind {
    match value.kind() {
        "inline_table" => SymbolKind::Module,
        "string" => SymbolKind::String,
        "integer" | "float" => SymbolKind::Number,
        "boolean" => SymbolKind::Boolean,
        "array" => SymbolKind::Array,
        _ => SymbolKind::Variable,
    }
}

fn toml_pairs(cx: &Cx, node: Node, depth: usize, out: &mut Vec<Symbol>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind() != "pair" {
            continue;
        }
        let (Some(key), Some(value)) = (child.named_child(0), child.named_child(1)) else {
            continue;
        };
        let mut s = symbol(toml_kind(value), cx.text(key), child, key);
        if value.kind() == "inline_table" {
            toml_pairs(cx, value, depth + 1, &mut s.children);
        }
        out.push(s);
    }
}

fn toml_symbols(cx: &Cx, root: Node, out: &mut Vec<Symbol>) {
    toml_pairs(cx, root, 0, out);
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        let kind = match child.kind() {
            "table" => SymbolKind::Module,
            "table_array_element" => SymbolKind::Array,
            _ => continue,
        };
        let Some(key) = child.named_child(0) else {
            continue;
        };
        let mut s = symbol(kind, cx.text(key), child, key);
        toml_pairs(cx, child, 1, &mut s.children);
        out.push(s);
    }
}

// ---- Markdown ---------------------------------------------------------------------------

/// Headings as VS Code's Markdown language service names them ("## Title"). A heading's
/// section runs to the line before the next heading of the same or a higher level.
fn markdown_symbols(cx: &Cx, root: Node, out: &mut Vec<Symbol>) {
    let mut headings = Vec::new();
    collect_headings(cx, root, 0, &mut headings);
    let len = cx.rope.len_bytes();
    // (level, symbol) stack of open sections.
    let mut stack: Vec<(usize, Symbol)> = Vec::new();
    for (i, (level, text, node)) in headings.iter().enumerate() {
        let end = headings[i + 1..]
            .iter()
            .find(|(l, _, _)| l <= level)
            .map_or(len, |(_, _, next)| next.start_byte());
        let mut s = symbol(
            SymbolKind::String,
            format!("{} {}", "#".repeat(*level), text),
            *node,
            *node,
        );
        s.range = node.start_byte()..strip_line_break(cx.rope, node.start_byte(), end);
        while stack.last().is_some_and(|(l, _)| l >= level) {
            close_section(&mut stack, out);
        }
        stack.push((*level, s));
    }
    while !stack.is_empty() {
        close_section(&mut stack, out);
    }
}

fn close_section(stack: &mut Vec<(usize, Symbol)>, out: &mut Vec<Symbol>) {
    if let Some((_, s)) = stack.pop() {
        match stack.last_mut() {
            Some((_, parent)) => parent.children.push(s),
            None => out.push(s),
        }
    }
}

/// ATX and setext headings of the document body (not inside quotes or lists), in order.
fn collect_headings<'t>(
    cx: &Cx,
    node: Node<'t>,
    depth: usize,
    out: &mut Vec<(usize, String, Node<'t>)>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "section" => collect_headings(cx, child, depth + 1, out),
            "atx_heading" | "setext_heading" => {
                let (level, text) = heading_parts(cx, child);
                out.push((level, text, child));
            }
            _ => {}
        }
    }
}

fn heading_parts(cx: &Cx, heading: Node) -> (usize, String) {
    let mut level = 1;
    let mut text = String::new();
    let mut cursor = heading.walk();
    for part in heading.named_children(&mut cursor) {
        let kind = part.kind();
        if let Some(n) = kind
            .strip_prefix("atx_h")
            .and_then(|k| k.strip_suffix("_marker"))
            .and_then(|n| n.parse().ok())
        {
            level = n;
        } else if kind == "setext_h2_underline" {
            level = 2;
        } else if kind == "inline" || kind == "paragraph" {
            text = cx.text(part);
        }
    }
    (level, strip_closing_sequence(text.trim()).to_string())
}

/// CommonMark's optional closing sequence: trailing `#`s preceded by a space or tab (or
/// making up the whole content). `# C#` keeps its `#`.
fn strip_closing_sequence(text: &str) -> &str {
    let open = text.trim_end_matches('#');
    if open.len() < text.len() && (open.is_empty() || open.ends_with([' ', '\t'])) {
        open.trim_end()
    } else {
        text
    }
}

/// `end` without the one line break before it.
fn strip_line_break(rope: &Rope, start: usize, end: usize) -> usize {
    let tail = rope.slice(start.max(end.saturating_sub(2))..end);
    if tail.ends_with("\r\n") {
        end - 2
    } else if tail.ends_with('\n') || tail.ends_with('\r') {
        end - 1
    } else {
        end
    }
}

// ---- CSS: the CSS language service's `findDocumentSymbols` ------------------------------

/// A symbol in document order and the range its children must lie in (its declarations
/// block), as `collectDocumentSymbols` reports them.
struct Flat {
    symbol: Symbol,
    holds: Option<Range<usize>>,
}

/// VS Code's css-language-features server (`findDocumentSymbols` over
/// `collectDocumentSymbols`): every selector of a rule set is a `Class` from the selector to
/// the end of the rule; `@media <queries>` and `@scope` are `Module`s; `@keyframes <name>`
/// and `@font-face` are `Class`es. A symbol is the child of the most recent symbol whose
/// declarations block contains it, found on a stack, so in `.a, .b { .c {} }` `.c` is a
/// child of `.b` only.
fn css_symbols(cx: &Cx, root: Node, out: &mut Vec<Symbol>) {
    let mut flat = Vec::new();
    css_collect(cx, root, 0, &mut flat);
    // Arena: each entry's children as indices, then built bottom-up.
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); flat.len()];
    let mut roots = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..flat.len() {
        let range = flat[i].symbol.range.clone();
        let mut parent = stack.pop();
        while let Some(p) = parent {
            let holds = flat[p].holds.as_ref().expect("only holders are stacked");
            if holds.start <= range.start && range.end <= holds.end {
                break;
            }
            parent = stack.pop();
        }
        match parent {
            Some(p) => {
                children[p].push(i);
                stack.push(p);
            }
            None => roots.push(i),
        }
        if flat[i].holds.is_some() {
            stack.push(i);
        }
    }
    let mut built: Vec<Option<Symbol>> = flat.into_iter().map(|f| Some(f.symbol)).collect();
    for i in (0..built.len()).rev() {
        let kids: Vec<Symbol> = children[i]
            .iter()
            .filter_map(|&c| built[c].take())
            .collect();
        if let Some(s) = built[i].as_mut() {
            s.children = kids;
        }
    }
    out.extend(roots.into_iter().filter_map(|i| built[i].take()));
}

fn css_flat(
    kind: SymbolKind,
    name: String,
    range: Range<usize>,
    selection: Option<Range<usize>>,
    holds: Option<Node>,
) -> Flat {
    let selection = selection
        .filter(|s| range.start <= s.start && s.end <= range.end)
        .unwrap_or(range.start..range.start);
    Flat {
        symbol: Symbol {
            name,
            detail: None,
            kind,
            range,
            selection_range: selection,
            children: Vec::new(),
            deprecated: false,
        },
        holds: holds.map(|n| n.byte_range()),
    }
}

/// Pre-order, as the CSS parser's `accept` visits nodes.
fn css_collect(cx: &Cx, node: Node, depth: usize, out: &mut Vec<Flat>) {
    use SymbolKind::{Class, Module};
    if depth > MAX_DEPTH {
        return;
    }
    fn block(n: Node) -> Option<Node> {
        let mut c = n.walk();
        n.named_children(&mut c).find(|k| k.kind() == "block")
    }
    match node.kind() {
        "rule_set" => {
            let mut c = node.walk();
            let selectors = node
                .named_children(&mut c)
                .find(|k| k.kind() == "selectors");
            if let Some(selectors) = selectors {
                let mut c = selectors.walk();
                for sel in selectors.named_children(&mut c) {
                    if sel.kind() == "comment" {
                        continue;
                    }
                    let range = sel.start_byte()..node.end_byte();
                    out.push(css_flat(
                        Class,
                        cx.text(sel),
                        range,
                        Some(sel.byte_range()),
                        block(node),
                    ));
                }
            }
        }
        "media_statement" => {
            let mut c = node.walk();
            let queries: Vec<Node> = node
                .named_children(&mut c)
                .filter(|k| !matches!(k.kind(), "block" | "comment"))
                .collect();
            if let (Some(first), Some(last)) = (queries.first(), queries.last()) {
                let list = first.start_byte()..last.end_byte();
                let name = format!("@media {}", cx.rope.slice(list.clone()));
                out.push(css_flat(
                    Module,
                    name,
                    node.byte_range(),
                    Some(list),
                    block(node),
                ));
            }
        }
        "keyframes_statement" => {
            let mut c = node.walk();
            let name = node
                .named_children(&mut c)
                .find(|k| k.kind() == "keyframes_name");
            let mut c = node.walk();
            let list = node
                .named_children(&mut c)
                .find(|k| k.kind() == "keyframe_block_list");
            let text = name.map(|n| cx.text(n)).unwrap_or_default();
            out.push(css_flat(
                Class,
                format!("@keyframes {text}"),
                node.byte_range(),
                name.map(|n| n.byte_range()),
                list,
            ));
        }
        "at_rule" => {
            let is_font_face = node
                .named_child(0)
                .is_some_and(|k| k.kind() == "at_keyword" && cx.text(k) == "@font-face");
            if is_font_face {
                out.push(css_flat(
                    Class,
                    "@font-face".into(),
                    node.byte_range(),
                    None,
                    block(node),
                ));
            }
        }
        "scope_statement" => {
            // `@scope (<start>) to (<end>)`: the limits run from the first `(` to the last
            // `)`, and are named `<start> → <end>` (`ScopeLimits.getName`).
            let mut c = node.walk();
            let kids: Vec<Node> = node.children(&mut c).collect();
            let mut start = None;
            let mut end = None;
            let mut after_to = false;
            let mut limits: Option<Range<usize>> = None;
            for k in &kids {
                match k.kind() {
                    "(" | ")" => {
                        let r = k.byte_range();
                        limits = Some(limits.map_or(r.clone(), |l| l.start..r.end));
                    }
                    "to" => after_to = true,
                    "@scope" | "block" | "comment" => {}
                    _ if k.is_named() => {
                        if after_to {
                            end = Some(*k);
                        } else {
                            start = Some(*k);
                        }
                    }
                    _ => {}
                }
            }
            let mut name = String::new();
            if let Some(s) = start {
                name.push_str(&cx.text(s));
            }
            if let Some(e) = end {
                if start.is_some() {
                    name.push(' ');
                }
                name.push_str("\u{2192} ");
                name.push_str(&cx.text(e));
            }
            let full = if name.is_empty() {
                "@scope".to_string()
            } else {
                format!("@scope {name}")
            };
            out.push(css_flat(
                Module,
                full,
                node.byte_range(),
                limits,
                block(node),
            ));
        }
        _ => {}
    }
    let mut c = node.walk();
    for child in node.named_children(&mut c) {
        css_collect(cx, child, depth + 1, out);
    }
}
