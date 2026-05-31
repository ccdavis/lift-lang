//! Completion: keywords, in-scope symbols, and (after `.`) built-in methods.
//!
//! v1 limitation: member completion does not yet infer the receiver's type at
//! the cursor, so it offers the union of all built-in methods (String, List,
//! Map) with the owning type shown in the detail text. Receiver-type-aware
//! filtering is a planned follow-up.

use ropey::Rope;
use tower_lsp::lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, Position};

use crate::lsp::analysis;
use crate::lsp::conversions::position_to_byte;
use crate::syntax::DataType;

const KEYWORDS: &[&str] = &[
    "let", "var", "function", "if", "else", "while", "type", "output", "len", "and", "or", "not",
    "cpy", "struct", "return", "List", "Map", "Set", "of", "to", "true", "false", "Lambda",
];

/// (method name, owning type) for the built-in methods, mirroring
/// `BuiltinMethod::from_name` in `syntax.rs`.
const BUILTIN_METHODS: &[(&str, &str)] = &[
    ("upper", "Str"),
    ("lower", "Str"),
    ("substring", "Str"),
    ("contains", "Str"),
    ("trim", "Str"),
    ("split", "Str"),
    ("replace", "Str"),
    ("starts_with", "Str"),
    ("ends_with", "Str"),
    ("is_empty", "Str"),
    ("first", "List"),
    ("last", "List"),
    ("contains", "List"),
    ("slice", "List"),
    ("reverse", "List"),
    ("join", "List"),
    ("is_empty", "List"),
    ("keys", "Map"),
    ("values", "Map"),
    ("contains_key", "Map"),
    ("is_empty", "Map"),
];

pub fn completions(
    rope: &Rope,
    pos: Position,
    ctx: Option<&CompletionContext>,
) -> Vec<CompletionItem> {
    if is_member_access(rope, pos, ctx) {
        return method_items();
    }

    let mut items: Vec<CompletionItem> = KEYWORDS
        .iter()
        .map(|kw| CompletionItem {
            label: kw.to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            ..Default::default()
        })
        .collect();

    let symbols = analysis::analyze_symbols(&rope.to_string());
    for (name, ty) in symbols.all_symbols() {
        let kind = if matches!(ty, DataType::Fn { .. }) {
            CompletionItemKind::FUNCTION
        } else {
            CompletionItemKind::VARIABLE
        };
        items.push(CompletionItem {
            label: name,
            kind: Some(kind),
            detail: Some(type_label(&ty)),
            ..Default::default()
        });
    }
    items
}

/// True when completion was triggered by `.` or the character immediately
/// before the cursor is a `.` — i.e. we're completing a member.
fn is_member_access(rope: &Rope, pos: Position, ctx: Option<&CompletionContext>) -> bool {
    if ctx
        .and_then(|c| c.trigger_character.as_deref())
        .is_some_and(|c| c == ".")
    {
        return true;
    }
    let byte = position_to_byte(rope, pos);
    let char_idx = rope.byte_to_char(byte.min(rope.len_bytes()));
    char_idx > 0 && rope.char(char_idx - 1) == '.'
}

fn method_items() -> Vec<CompletionItem> {
    BUILTIN_METHODS
        .iter()
        .map(|(name, owner)| CompletionItem {
            label: name.to_string(),
            kind: Some(CompletionItemKind::METHOD),
            detail: Some(format!("{owner} method")),
            ..Default::default()
        })
        .collect()
}

fn type_label(ty: &DataType) -> String {
    match ty {
        DataType::Int => "Int".to_string(),
        DataType::Flt => "Flt".to_string(),
        DataType::Str => "Str".to_string(),
        DataType::Bool => "Bool".to_string(),
        DataType::Unit => "Unit".to_string(),
        DataType::Unsolved => "?".to_string(),
        DataType::TypeRef(name) => name.clone(),
        other => format!("{other:?}"),
    }
}
