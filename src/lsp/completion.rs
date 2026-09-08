//! Completion: keywords, in-scope symbols, and (after `.`) callable methods.
//!
//! The server can't hold a [`SymbolTable`] between requests — it contains
//! `Rc<str>`, so it is neither `Send` nor `Sync`, while `tower-lsp` requires the
//! backend to be both. Instead, [`snapshot`] projects a table (and the
//! document's [`Index`]) down to the completion items it implies, which are
//! plain owned data and cross threads freely. The per-keystroke completion
//! path does no parsing and no symbol-table work: it reads the text around
//! the cursor, picks one of two prebuilt lists and filters it.
//!
//! Member completion looks at the receiver. When it is an identifier whose
//! type the snapshot knows (or a string/list/map literal), only the methods of
//! that type are offered: the built-ins whose owner matches plus user methods
//! declared on the type or on any alias name it goes by. An unknown receiver
//! (a call result, a field, a chain) still gets every method.
//!
//! Remaining limitation: identifier completion is scope-blind —
//! `SymbolTable::all_symbols` returns symbols from every scope, and the
//! snapshot's receiver types are keyed by name alone, so a shadowed name
//! reports whichever binding the table lists first.

use std::collections::HashMap;

use ropey::Rope;
use tower_lsp::lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, Position};

use crate::lsp::conversions::position_to_byte;
use crate::lsp::index::{DefKind, Definition, Index};
use crate::symboltable::SymbolTable;
use crate::syntax::{BuiltinMethod, DataType};

const KEYWORDS: &[&str] = &[
    "let",
    "var",
    "function",
    "if",
    "else",
    "while",
    "for",
    "match",
    "type",
    "output",
    "len",
    "and",
    "or",
    "not",
    "Set",
    "set",
    "in",
    "union",
    "intersection",
    "difference",
    "subset",
    "cpy",
    "struct",
    "enum",
    "self",
    "List",
    "Map",
    "Range",
    "Fn",
    "Int",
    "Flt",
    "Str",
    "Bool",
    "Unit",
    "of",
    "to",
    "true",
    "false",
    "Lambda",
];

/// How far back from the cursor to look for the receiver of a member access.
const LOOKBACK_BYTES: usize = 512;

/// A method item together with the type it belongs to.
#[derive(Clone, Debug)]
struct MemberItem {
    owner: String,
    item: CompletionItem,
}

/// Completion items derived from one analysis of a document.
///
/// Built once per successful parse and reused for every completion request
/// against that revision. Owned data only, so the server can hold it across
/// `.await` points.
#[derive(Clone, Debug, Default)]
pub struct CompletionSnapshot {
    /// Offered for a bare identifier: keywords, every named symbol, and the
    /// user's type names.
    identifiers: Vec<CompletionItem>,
    /// Offered after a `.`: built-in and user-defined methods, each tagged
    /// with its owning type.
    members: Vec<MemberItem>,
    /// Variable name → the type names its methods are looked up under: the
    /// base type (`Str`, `List`, `Map`, a struct name) plus every alias name
    /// on the way to it. Names with a type that has no methods (`Int`) map
    /// to their own name; names whose type is unknown are absent.
    receivers: HashMap<String, Vec<String>>,
}

/// Project a symbol table and the document index into the completion items
/// they imply.
pub fn snapshot(symbols: &SymbolTable, index: &Index) -> CompletionSnapshot {
    let mut defs_by_name: HashMap<&str, &Definition> = HashMap::new();
    for def in index.definitions() {
        defs_by_name.entry(def.name.as_str()).or_insert(def);
    }
    CompletionSnapshot {
        identifiers: identifier_items(symbols, index, &defs_by_name),
        members: method_items(symbols, &defs_by_name),
        receivers: receiver_types(symbols),
    }
}

/// Build completion items at `pos` from a previously captured [`snapshot`].
pub fn completions(
    rope: &Rope,
    pos: Position,
    ctx: Option<&CompletionContext>,
    snapshot: &CompletionSnapshot,
) -> Vec<CompletionItem> {
    let cursor = cursor_context(rope, pos, ctx);
    let prefix = cursor.prefix.to_ascii_lowercase();
    let matches = |label: &str| label.to_ascii_lowercase().starts_with(&prefix);

    if !cursor.member {
        return snapshot
            .identifiers
            .iter()
            .filter(|item| matches(&item.label))
            .cloned()
            .collect();
    }

    let owners: Option<Vec<String>> = match &cursor.receiver {
        Receiver::Unknown => None,
        Receiver::Literal(owner) => Some(vec![owner.to_string()]),
        Receiver::Identifier(name) => snapshot.receivers.get(name).cloned(),
    };
    snapshot
        .members
        .iter()
        .filter(|m| {
            owners
                .as_ref()
                .is_none_or(|owners| owners.contains(&m.owner))
        })
        .filter(|m| matches(&m.item.label))
        .map(|m| m.item.clone())
        .collect()
}

/// What sits before a `.` under completion.
#[derive(Debug, PartialEq)]
enum Receiver {
    /// Not an identifier or literal we can type (`f().`, `a.b.`, `(x).`).
    Unknown,
    /// A plain identifier, looked up in the snapshot's receiver types.
    Identifier(String),
    /// A string, list or map literal — its owner type is known outright.
    Literal(&'static str),
}

#[derive(Debug)]
struct CursorContext {
    /// Completing after a `.`.
    member: bool,
    receiver: Receiver,
    /// The identifier characters typed so far, for prefix filtering.
    prefix: String,
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Up to [`LOOKBACK_BYTES`] of text before `byte`, on a char boundary.
fn text_before(rope: &Rope, byte: usize) -> String {
    let end = byte.min(rope.len_bytes());
    let start = end.saturating_sub(LOOKBACK_BYTES);
    let start_char = rope.byte_to_char(start);
    let end_char = rope.byte_to_char(end);
    rope.slice(start_char..end_char).to_string()
}

/// Read the cursor's surroundings: the partial identifier being typed, whether
/// it follows a `.`, and what the receiver before that `.` is.
fn cursor_context(rope: &Rope, pos: Position, ctx: Option<&CompletionContext>) -> CursorContext {
    let before = text_before(rope, position_to_byte(rope, pos));
    let prefix_start = before.trim_end_matches(is_ident_char).len();
    let (head, prefix) = before.split_at(prefix_start);

    // `1..` is a range, not a member access.
    let after_dot = head.ends_with('.') && !head.ends_with("..");
    let triggered = ctx
        .and_then(|c| c.trigger_character.as_deref())
        .is_some_and(|c| c == ".");
    let member = after_dot || (triggered && prefix.is_empty() && !head.ends_with(".."));

    let receiver = if !after_dot {
        Receiver::Unknown
    } else {
        let before_dot = head[..head.len() - 1].trim_end();
        if before_dot.ends_with('\'') {
            Receiver::Literal("Str")
        } else if before_dot.ends_with(']') {
            Receiver::Literal("List")
        } else if before_dot.ends_with('}') {
            Receiver::Literal("Map")
        } else {
            let ident_start = before_dot.trim_end_matches(is_ident_char).len();
            let ident = &before_dot[ident_start..];
            let chained = before_dot[..ident_start].trim_end().ends_with('.');
            if ident.is_empty() || ident.starts_with(|c: char| c.is_ascii_digit()) || chained {
                Receiver::Unknown
            } else {
                Receiver::Identifier(ident.to_string())
            }
        }
    };

    CursorContext {
        member,
        receiver,
        prefix: prefix.to_string(),
    }
}

fn identifier_items(
    symbols: &SymbolTable,
    index: &Index,
    defs_by_name: &HashMap<&str, &Definition>,
) -> Vec<CompletionItem> {
    let mut items: Vec<CompletionItem> = KEYWORDS
        .iter()
        .map(|kw| CompletionItem {
            label: kw.to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            ..Default::default()
        })
        .collect();

    for (name, ty) in symbols.all_symbols() {
        if name.starts_with('@') {
            continue;
        }
        let def = defs_by_name.get(name.as_str());
        let (kind, detail) = match def.map(|d| d.kind) {
            Some(DefKind::Function) => (
                CompletionItemKind::FUNCTION,
                def.map(|d| d.hover_text()).unwrap_or_default(),
            ),
            Some(DefKind::Variable) | Some(DefKind::Parameter) => (
                CompletionItemKind::VARIABLE,
                def.map(|d| d.type_text.clone()).unwrap_or_default(),
            ),
            _ if matches!(ty, DataType::Fn { .. }) => {
                (CompletionItemKind::FUNCTION, type_label(&ty))
            }
            _ => (CompletionItemKind::VARIABLE, type_label(&ty)),
        };
        items.push(CompletionItem {
            label: name,
            kind: Some(kind),
            detail: Some(detail),
            ..Default::default()
        });
    }

    // Type names live in a separate table and are not among `all_symbols`.
    let mut seen_types = std::collections::HashSet::new();
    for def in index
        .definitions()
        .iter()
        .filter(|d| d.kind == DefKind::Type)
    {
        if !seen_types.insert(def.name.as_str()) {
            continue;
        }
        let kind = if def.type_text.starts_with("struct(") {
            CompletionItemKind::STRUCT
        } else if def.type_text.starts_with("enum(") {
            CompletionItemKind::ENUM
        } else {
            CompletionItemKind::CLASS
        };
        items.push(CompletionItem {
            label: def.name.clone(),
            kind: Some(kind),
            detail: Some(def.hover_text()),
            ..Default::default()
        });
    }
    items
}

/// Everything callable after a `.`: the built-ins from `BuiltinMethod::ALL`
/// plus any user-defined methods the document declared (`function
/// Str.exclaim(): Str { … }`), which reach us as dotted `Type.method` symbols.
fn method_items(
    symbols: &SymbolTable,
    defs_by_name: &HashMap<&str, &Definition>,
) -> Vec<MemberItem> {
    let mut items: Vec<MemberItem> = BuiltinMethod::ALL
        .iter()
        .map(|(owner, name, _)| MemberItem {
            owner: owner.to_string(),
            item: CompletionItem {
                label: name.to_string(),
                kind: Some(CompletionItemKind::METHOD),
                detail: Some(format!("{owner} method")),
                ..Default::default()
            },
        })
        .collect();

    // A user-defined method can share a name with a built-in on another type
    // (e.g. `Person.is_empty`), so dedupe on the (type, name) pair rather than
    // the bare name.
    let builtins: std::collections::HashSet<(&str, &str)> = BuiltinMethod::ALL
        .iter()
        .map(|(owner, name, _)| (*owner, *name))
        .collect();

    for (owner, name, ty) in symbols.method_symbols() {
        if builtins.contains(&(owner.as_str(), name.as_str())) {
            continue;
        }
        let dotted = format!("{owner}.{name}");
        let detail = match defs_by_name.get(dotted.as_str()) {
            Some(def) => def.hover_text(),
            None => match &ty {
                DataType::Unsolved => format!("{owner} method"),
                other => format!("{owner} method → {}", type_label(other)),
            },
        };
        items.push(MemberItem {
            owner,
            item: CompletionItem {
                label: name,
                kind: Some(CompletionItemKind::METHOD),
                detail: Some(detail),
                ..Default::default()
            },
        });
    }
    for (owner, ty) in symbols.all_types() {
        let Some(def) = enum_for_completion(&ty, symbols) else {
            continue;
        };
        for variant in &def.variants {
            items.push(MemberItem {
                owner: owner.clone(),
                item: CompletionItem {
                    label: variant.name.clone(),
                    kind: Some(CompletionItemKind::ENUM_MEMBER),
                    detail: Some(format!(
                        "{} variant ({})",
                        def.name,
                        variant
                            .fields
                            .iter()
                            .map(|p| format!("{}: {}", p.name, type_label(&p.data_type)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                    ..Default::default()
                },
            });
        }
    }
    items
}

/// For every named symbol whose type is known, the type names its methods are
/// declared under. See [`CompletionSnapshot::receivers`].
fn receiver_types(symbols: &SymbolTable) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    for (name, ty) in symbols.all_symbols() {
        if let Some(owners) = owner_names(&ty, symbols) {
            out.insert(name, owners);
        }
    }
    for (name, ty) in symbols.all_types() {
        if enum_for_completion(&ty, symbols).is_some() {
            out.insert(name.clone(), vec![name]);
        }
    }
    out
}

fn enum_for_completion(
    ty: &DataType,
    symbols: &SymbolTable,
) -> Option<Box<crate::syntax::EnumDef>> {
    let mut current = ty.clone();
    for _ in 0..32 {
        match current {
            DataType::Enum(def) => return Some(def),
            DataType::TypeRef(name) => current = symbols.lookup_type(&name, 0)?,
            _ => return None,
        }
    }
    None
}

/// The type names a value of type `ty` can have methods looked up under, or
/// `None` when the type is unknown. An alias contributes its own name and
/// then whatever it resolves to: `type Name = Str` gives `[Name, Str]`.
fn owner_names(ty: &DataType, symbols: &SymbolTable) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut current = ty.clone();
    // Aliases may chain; a cycle is a compile error but the snapshot is taken
    // even for documents that failed to check, so bound the walk.
    for _ in 0..32 {
        match current {
            DataType::Unsolved | DataType::Fn { .. } => return None,
            DataType::Unit | DataType::Range => break,
            DataType::Str => {
                names.push("Str".to_string());
                break;
            }
            DataType::Int | DataType::IntConstraint(_) | DataType::IntSubset(_) => {
                names.push("Int".to_string());
                break;
            }
            DataType::Flt => {
                names.push("Flt".to_string());
                break;
            }
            DataType::Bool => {
                names.push("Bool".to_string());
                break;
            }
            DataType::List { .. } => {
                names.push("List".to_string());
                break;
            }
            DataType::Set { .. } => {
                names.push("Set".to_owned());
                break;
            }
            DataType::Map { .. } => {
                names.push("Map".to_string());
                break;
            }
            DataType::Struct(def) => {
                if !names.contains(&def.name) {
                    names.push(def.name.clone());
                }
                break;
            }
            DataType::Enum(def) => {
                if !names.contains(&def.name) {
                    names.push(def.name.clone());
                }
                break;
            }
            DataType::TypeRef(alias) => {
                if names.contains(&alias) {
                    break;
                }
                let next = symbols.lookup_type(&alias, 0);
                names.push(alias);
                match next {
                    Some(resolved) => current = resolved,
                    None => break,
                }
            }
        }
    }
    Some(names)
}

fn type_label(ty: &DataType) -> String {
    crate::lsp::index::render_type(ty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsp::analysis;

    /// Completion over `src` with the snapshot derived from `src` itself — for
    /// cases where the buffer parses.
    fn labels(src: &str, line: u32, character: u32) -> Vec<String> {
        labels_with_symbols(src, src, line, character)
    }

    /// Completion over in-progress text `src` using the snapshot from
    /// `last_good` — mirroring how the server keeps the last revision that
    /// parsed while the user is mid-edit.
    fn labels_with_symbols(src: &str, last_good: &str, line: u32, character: u32) -> Vec<String> {
        let snap = analysis::snapshot_for(last_good).completions;
        let rope = Rope::from_str(src);
        completions(&rope, Position::new(line, character), None, &snap)
            .into_iter()
            .map(|i| i.label)
            .collect()
    }

    #[test]
    fn identifier_completion_offers_keywords_and_symbols() {
        let src = "let alpha = 5;\nlet beta = alpha + 1;\noutput(beta)";
        let got = labels(src, 2, 0);
        assert!(got.contains(&"let".to_string()));
        assert!(got.contains(&"alpha".to_string()));
        assert!(got.contains(&"beta".to_string()));
    }

    #[test]
    fn identifier_completion_filters_on_the_typed_prefix() {
        let src = "let alpha = 5;\nlet beta = alpha + 1;\noutput(al)";
        // Cursor after `al`.
        let got = labels_with_symbols(src, "let alpha = 5;\nlet beta = alpha + 1", 2, 9);
        assert_eq!(got, vec!["alpha".to_string()], "got: {got:?}");
    }

    #[test]
    fn identifier_completion_includes_functions_and_types() {
        let src = "type Person = struct(name: Str);\nfunction greet(who: Str): Str { who };\noutput(greet(who: 'x'))";
        let snap = analysis::snapshot_for(src).completions;
        let items = completions(&Rope::from_str(src), Position::new(2, 0), None, &snap);
        let greet = items
            .iter()
            .find(|i| i.label == "greet")
            .expect("function should be offered");
        assert_eq!(greet.kind, Some(CompletionItemKind::FUNCTION));
        assert_eq!(
            greet.detail.as_deref(),
            Some("function greet(who: Str): Str")
        );
        let person = items
            .iter()
            .find(|i| i.label == "Person")
            .expect("type should be offered");
        assert_eq!(person.kind, Some(CompletionItemKind::STRUCT));
    }

    #[test]
    fn member_completion_offers_only_the_receivers_methods() {
        // Cursor sits right after the `.` — this text does not parse, which is
        // the normal state of a buffer mid-edit.
        let got = labels_with_symbols("let s = 'hi';\noutput(s.)", "let s = 'hi'", 1, 9);
        assert!(got.contains(&"upper".to_string()), "got: {got:?}");
        assert!(
            !got.contains(&"keys".to_string()),
            "map method offered on a string; got: {got:?}"
        );
        assert!(
            !got.contains(&"first".to_string()),
            "list method offered on a string; got: {got:?}"
        );
    }

    #[test]
    fn member_completion_filters_on_the_typed_prefix() {
        let got = labels_with_symbols("let s = 'hi';\noutput(s.up)", "let s = 'hi'", 1, 11);
        assert_eq!(got, vec!["upper".to_string()], "got: {got:?}");
    }

    #[test]
    fn member_completion_on_a_list_variable() {
        let got = labels_with_symbols("let xs = [1, 2];\noutput(xs.)", "let xs = [1, 2]", 1, 10);
        assert!(got.contains(&"first".to_string()), "got: {got:?}");
        assert!(got.contains(&"is_empty".to_string()), "got: {got:?}");
        assert!(!got.contains(&"upper".to_string()), "got: {got:?}");
    }

    #[test]
    fn member_completion_on_a_map_variable() {
        let got = labels_with_symbols("let m = #{'a': 1};\noutput(m.)", "let m = #{'a': 1}", 1, 9);
        assert!(got.contains(&"keys".to_string()), "got: {got:?}");
        assert!(!got.contains(&"upper".to_string()), "got: {got:?}");
    }

    #[test]
    fn member_completion_on_literals() {
        let got = labels_with_symbols("output('hi'.)", "let s = 'hi'", 0, 12);
        assert!(got.contains(&"upper".to_string()), "got: {got:?}");
        assert!(!got.contains(&"keys".to_string()), "got: {got:?}");
        let got = labels_with_symbols("output([1].)", "let s = 'hi'", 0, 11);
        assert!(got.contains(&"first".to_string()), "got: {got:?}");
        assert!(!got.contains(&"upper".to_string()), "got: {got:?}");
    }

    #[test]
    fn unknown_receiver_offers_everything() {
        let got = labels_with_symbols("let s = 'hi';\noutput(f(x: s).)", "let s = 'hi'", 1, 15);
        assert!(got.contains(&"upper".to_string()), "got: {got:?}");
        assert!(got.contains(&"keys".to_string()), "got: {got:?}");
        assert!(got.contains(&"first".to_string()), "got: {got:?}");
    }

    #[test]
    fn range_operator_is_not_member_access() {
        let got = labels_with_symbols("let r = 1..", "let s = 'hi'", 0, 11);
        assert!(got.contains(&"let".to_string()), "got: {got:?}");
        assert!(!got.contains(&"upper".to_string()), "got: {got:?}");
    }

    #[test]
    fn member_completion_includes_user_defined_methods() {
        let defined = "function Str.exclaim(): Str { self + '!' };\nlet s = 'hi'";
        let editing = "function Str.exclaim(): Str { self + '!' };\nlet s = 'hi';\noutput(s.)";
        let got = labels_with_symbols(editing, defined, 2, 9);
        assert!(
            got.contains(&"exclaim".to_string()),
            "user-defined method missing from member completion; got: {got:?}"
        );
        // Built-ins are still there alongside it.
        assert!(got.contains(&"upper".to_string()), "got: {got:?}");
    }

    #[test]
    fn user_method_detail_is_its_signature() {
        let defined = "function Str.exclaim(): Str { self + '!' };\nlet s = 'hi'";
        let snap = analysis::snapshot_for(defined).completions;
        let items = completions(
            &Rope::from_str("let s = 'hi';\noutput(s.)"),
            Position::new(1, 9),
            None,
            &snap,
        );
        let exclaim = items.iter().find(|i| i.label == "exclaim").expect("method");
        assert_eq!(
            exclaim.detail.as_deref(),
            Some("function Str.exclaim(): Str")
        );
    }

    #[test]
    fn methods_on_an_alias_are_offered_with_the_base_types_builtins() {
        let defined =
            "type Name = Str;\nfunction Name.shout(): Str { self + '!' };\nlet n: Name = 'x'";
        let editing = "type Name = Str;\nfunction Name.shout(): Str { self + '!' };\nlet n: Name = 'x';\noutput(n.)";
        let got = labels_with_symbols(editing, defined, 3, 9);
        assert!(got.contains(&"shout".to_string()), "got: {got:?}");
        assert!(got.contains(&"upper".to_string()), "got: {got:?}");
        assert!(!got.contains(&"keys".to_string()), "got: {got:?}");
    }

    #[test]
    fn struct_receiver_offers_only_its_methods() {
        let defined =
            "type P = struct(n: Int);\nfunction P.get(): Int { self.n };\nlet p = P(n: 1)";
        let editing =
            "type P = struct(n: Int);\nfunction P.get(): Int { self.n };\nlet p = P(n: 1);\noutput(p.)";
        let got = labels_with_symbols(editing, defined, 3, 9);
        assert_eq!(got, vec!["get".to_string()], "got: {got:?}");
    }

    #[test]
    fn enum_type_completion_offers_variants_including_through_aliases() {
        let defined = "type Result = enum(Ok(value: Int), Error(message: Str)); type R = Result";
        let got = labels_with_symbols(
            "type Result = enum(Ok(value: Int), Error(message: Str)); type R = Result; let x = R.",
            defined,
            0,
            89,
        );
        assert!(got.contains(&"Ok".to_string()), "got: {got:?}");
        assert!(got.contains(&"Error".to_string()), "got: {got:?}");
        assert!(!got.contains(&"upper".to_string()), "got: {got:?}");
    }

    #[test]
    fn member_completion_does_not_duplicate_builtins() {
        let got = labels_with_symbols("let s = 'hi';\noutput(s.)", "let s = 'hi'", 1, 9);
        let uppers = got.iter().filter(|l| *l == "upper").count();
        assert_eq!(uppers, 1, "built-in listed more than once; got: {got:?}");
    }

    #[test]
    fn trigger_character_counts_as_member_access() {
        let snap = analysis::snapshot_for("let s = 'hi'").completions;
        let ctx = CompletionContext {
            trigger_kind: tower_lsp::lsp_types::CompletionTriggerKind::TRIGGER_CHARACTER,
            trigger_character: Some(".".to_string()),
        };
        let items = completions(
            &Rope::from_str("let s = 'hi';\noutput(s.)"),
            Position::new(1, 9),
            Some(&ctx),
            &snap,
        );
        assert!(items.iter().any(|i| i.label == "upper"));
        assert!(!items.iter().any(|i| i.label == "let"));
    }

    #[test]
    fn bare_identifiers_exclude_dotted_method_names() {
        let src = "function Str.exclaim(): Str { self + '!' };\nlet s = 'hi';\noutput(s)";
        let got = labels(src, 2, 0);
        assert!(
            !got.iter().any(|l| l.contains('.')),
            "dotted method names leaked into identifier completion; got: {got:?}"
        );
    }

    #[test]
    fn completion_survives_a_never_parsed_document() {
        let snap = analysis::Snapshot::builtins_only().completions;
        let rope = Rope::from_str("let = ;\nx.");
        let got: Vec<String> = completions(&rope, Position::new(1, 2), None, &snap)
            .into_iter()
            .map(|i| i.label)
            .collect();
        assert!(got.contains(&"upper".to_string()));
        assert!(got.contains(&"keys".to_string()));
    }
}
