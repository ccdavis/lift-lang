//! Completion: keywords, in-scope symbols, and (after `.`) callable methods.
//!
//! The server can't hold a [`SymbolTable`] between requests — it contains
//! `Rc<str>`, so it is neither `Send` nor `Sync`, while `tower-lsp` requires the
//! backend to be both. Instead, [`snapshot`] projects a table down to the
//! completion items it implies, which are plain owned data and cross threads
//! freely. That also means the per-keystroke completion path does no parsing and
//! no symbol-table work at all: it just picks one of two prebuilt lists.
//!
//! v1 limitations, both needing information the front-end doesn't record yet:
//!
//! * Member completion does not infer the receiver's type at the cursor, so it
//!   offers every method with the owning type shown in the detail text rather
//!   than filtering to the receiver's own methods.
//! * Identifier completion is scope-blind — `SymbolTable::all_symbols` returns
//!   symbols from every scope, because narrowing to the cursor's scope would
//!   need source spans on blocks.

use ropey::Rope;
use tower_lsp::lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, Position};

use crate::lsp::conversions::position_to_byte;
use crate::symboltable::SymbolTable;
use crate::syntax::{BuiltinMethod, DataType};

const KEYWORDS: &[&str] = &[
    "let", "var", "function", "if", "else", "while", "type", "output", "len", "and", "or", "not",
    "cpy", "struct", "self", "List", "Map", "Range", "Fn", "Int", "Flt", "Str", "Bool", "Unit",
    "of", "to", "true", "false", "Lambda",
];

/// Completion items derived from one analysis of a document.
///
/// Built once per successful parse and reused for every completion request
/// against that revision. Owned `String` data only, so the server can hold it
/// across `.await` points.
#[derive(Clone, Debug, Default)]
pub struct CompletionSnapshot {
    /// Offered for a bare identifier: keywords plus every named symbol.
    identifiers: Vec<CompletionItem>,
    /// Offered after a `.`: built-in and user-defined methods.
    members: Vec<CompletionItem>,
}

/// Project a symbol table into the completion items it implies.
pub fn snapshot(symbols: &SymbolTable) -> CompletionSnapshot {
    CompletionSnapshot {
        identifiers: identifier_items(symbols),
        members: method_items(symbols),
    }
}

/// Build completion items at `pos` from a previously captured [`snapshot`].
pub fn completions(
    rope: &Rope,
    pos: Position,
    ctx: Option<&CompletionContext>,
    snapshot: &CompletionSnapshot,
) -> Vec<CompletionItem> {
    if is_member_access(rope, pos, ctx) {
        snapshot.members.clone()
    } else {
        snapshot.identifiers.clone()
    }
}

fn identifier_items(symbols: &SymbolTable) -> Vec<CompletionItem> {
    let mut items: Vec<CompletionItem> = KEYWORDS
        .iter()
        .map(|kw| CompletionItem {
            label: kw.to_string(),
            kind: Some(CompletionItemKind::KEYWORD),
            ..Default::default()
        })
        .collect();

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

/// Everything callable after a `.`: the built-ins from `BuiltinMethod::ALL`
/// plus any user-defined methods the document declared (`function
/// Str.exclaim(): Str { … }`), which reach us as dotted `Type.method` symbols.
fn method_items(symbols: &SymbolTable) -> Vec<CompletionItem> {
    let mut items: Vec<CompletionItem> = BuiltinMethod::ALL
        .iter()
        .map(|(owner, name, _)| CompletionItem {
            label: name.to_string(),
            kind: Some(CompletionItemKind::METHOD),
            detail: Some(format!("{owner} method")),
            ..Default::default()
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
        let detail = match &ty {
            DataType::Unsolved => format!("{owner} method"),
            other => format!("{owner} method → {}", type_label(other)),
        };
        items.push(CompletionItem {
            label: name,
            kind: Some(CompletionItemKind::METHOD),
            detail: Some(detail),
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
        let snap = snapshot(&analysis::analyze_symbols(last_good));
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
    fn member_completion_offers_builtin_methods() {
        // Cursor sits right after the `.` — this text does not parse, which is
        // the normal state of a buffer mid-edit.
        let got = labels_with_symbols("let s = 'hi';\noutput(s.)", "let s = 'hi'", 1, 9);
        assert!(got.contains(&"upper".to_string()), "got: {got:?}");
        assert!(got.contains(&"keys".to_string()), "got: {got:?}");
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
    fn member_completion_does_not_duplicate_builtins() {
        let got = labels_with_symbols("let s = 'hi';\noutput(s.)", "let s = 'hi'", 1, 9);
        let uppers = got.iter().filter(|l| *l == "upper").count();
        assert_eq!(uppers, 1, "built-in listed more than once; got: {got:?}");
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
}
