//! Conversions between Lift's byte-offset source spans and LSP positions.
//!
//! LSP `Position.character` counts UTF-16 code units within a line, while
//! Lift spans are byte offsets. We use a `ropey::Rope` to map between them
//! efficiently (line lookups are O(log n)).

use ropey::Rope;
use tower_lsp::lsp_types::{Position, Range};

use crate::syntax::Span;

/// Byte offset → LSP `Position` (line + UTF-16 character). Offsets past the end
/// clamp to the document end.
pub fn byte_to_position(rope: &Rope, byte: usize) -> Position {
    let byte = byte.min(rope.len_bytes());
    let line = rope.byte_to_line(byte);
    let line_start = rope.line_to_byte(line);
    // Sum UTF-16 widths of the characters preceding `byte` on this line.
    let character: u32 = rope
        .byte_slice(line_start..byte)
        .chars()
        .map(|c| c.len_utf16() as u32)
        .sum();
    Position::new(line as u32, character)
}

/// LSP `Position` → byte offset. Clamps out-of-range lines/characters.
pub fn position_to_byte(rope: &Rope, pos: Position) -> usize {
    if rope.len_lines() == 0 {
        return 0;
    }
    let line = (pos.line as usize).min(rope.len_lines().saturating_sub(1));
    let line_start = rope.line_to_byte(line);
    let mut utf16: u32 = 0;
    let mut byte = line_start;
    for c in rope.line(line).chars() {
        if utf16 >= pos.character {
            break;
        }
        utf16 += c.len_utf16() as u32;
        byte += c.len_utf8();
    }
    byte
}

/// A Lift source `Span` → LSP `Range`. A zero/empty span collapses to a
/// zero-width range at the document start.
pub fn span_to_range(rope: &Rope, span: Span) -> Range {
    let start = span.start();
    let end = span.end().max(start);
    Range::new(byte_to_position(rope, start), byte_to_position(rope, end))
}
