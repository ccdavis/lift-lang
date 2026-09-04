//! Conversions between Lift's byte-offset source spans and LSP positions.
//!
//! LSP `Position.character` counts UTF-16 code units within a line, while
//! Lift spans are byte offsets. We use a `ropey::Rope` to map between them
//! efficiently (line lookups are O(log n)).

use ropey::Rope;
use tower_lsp::lsp_types::{Position, Range};

use crate::syntax::Span;

/// Byte offset → LSP `Position` (line + UTF-16 character). Offsets past the end
/// clamp to the document end; an offset inside a multi-byte character maps to
/// that character's start.
pub fn byte_to_position(rope: &Rope, byte: usize) -> Position {
    let byte = byte.min(rope.len_bytes());
    let byte = rope.char_to_byte(rope.byte_to_char(byte));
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

/// LSP `Position` → byte offset. A line past the last clamps to the document
/// end; a character past the end of its line clamps to the end of that line's
/// text, before the line break (as the protocol specifies).
pub fn position_to_byte(rope: &Rope, pos: Position) -> usize {
    let line = pos.line as usize;
    if line >= rope.len_lines() {
        return rope.len_bytes();
    }
    let line_start = rope.line_to_byte(line);
    let mut utf16: u32 = 0;
    let mut byte = line_start;
    for c in rope.line(line).chars() {
        if c == '\n' || c == '\r' || utf16 >= pos.character {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rope(s: &str) -> Rope {
        Rope::from_str(s)
    }

    #[test]
    fn ascii_positions_round_trip() {
        let r = rope("let x = 1;\noutput(x)");
        assert_eq!(byte_to_position(&r, 0), Position::new(0, 0));
        assert_eq!(byte_to_position(&r, 11), Position::new(1, 0));
        assert_eq!(byte_to_position(&r, 18), Position::new(1, 7));
        assert_eq!(position_to_byte(&r, Position::new(1, 0)), 11);
        assert_eq!(position_to_byte(&r, Position::new(1, 7)), 18);
    }

    /// `é` is two bytes but one UTF-16 unit.
    #[test]
    fn two_byte_char_counts_as_one_utf16_unit() {
        let r = rope("héllo");
        assert_eq!(byte_to_position(&r, 3), Position::new(0, 2));
        assert_eq!(position_to_byte(&r, Position::new(0, 2)), 3);
        assert_eq!(position_to_byte(&r, Position::new(0, 5)), 6);
    }

    /// An emoji is four bytes and a surrogate pair: two UTF-16 units.
    #[test]
    fn emoji_counts_as_two_utf16_units() {
        let r = rope("a😀b");
        assert_eq!(byte_to_position(&r, 1), Position::new(0, 1));
        assert_eq!(byte_to_position(&r, 5), Position::new(0, 3));
        assert_eq!(position_to_byte(&r, Position::new(0, 1)), 1);
        assert_eq!(position_to_byte(&r, Position::new(0, 3)), 5);
        // A position inside the surrogate pair lands after the character.
        assert_eq!(position_to_byte(&r, Position::new(0, 2)), 5);
    }

    #[test]
    fn crlf_line_endings() {
        let r = rope("ab\r\ncd\r\nef");
        assert_eq!(byte_to_position(&r, 4), Position::new(1, 0));
        assert_eq!(byte_to_position(&r, 9), Position::new(2, 1));
        assert_eq!(position_to_byte(&r, Position::new(1, 0)), 4);
        assert_eq!(position_to_byte(&r, Position::new(1, 2)), 6);
        assert_eq!(position_to_byte(&r, Position::new(2, 1)), 9);
    }

    #[test]
    fn character_past_end_of_line_clamps_before_the_line_break() {
        assert_eq!(position_to_byte(&rope("ab\ncd"), Position::new(0, 99)), 2);
        assert_eq!(position_to_byte(&rope("ab\r\ncd"), Position::new(0, 99)), 2);
        // On the last line it clamps to the end of the document.
        assert_eq!(position_to_byte(&rope("ab\ncd"), Position::new(1, 99)), 5);
    }

    #[test]
    fn line_past_end_of_document_clamps_to_the_end() {
        let r = rope("ab\ncd");
        assert_eq!(position_to_byte(&r, Position::new(99, 0)), 5);
        assert_eq!(position_to_byte(&r, Position::new(2, 0)), 5);
        assert_eq!(byte_to_position(&r, 999), Position::new(1, 2));
        // A document ending in a newline has an empty final line.
        let r = rope("ab\n");
        assert_eq!(position_to_byte(&r, Position::new(1, 0)), 3);
        assert_eq!(position_to_byte(&r, Position::new(7, 3)), 3);
    }

    #[test]
    fn empty_document() {
        let r = rope("");
        assert_eq!(byte_to_position(&r, 0), Position::new(0, 0));
        assert_eq!(byte_to_position(&r, 7), Position::new(0, 0));
        assert_eq!(position_to_byte(&r, Position::new(0, 0)), 0);
        assert_eq!(position_to_byte(&r, Position::new(0, 5)), 0);
        assert_eq!(position_to_byte(&r, Position::new(3, 3)), 0);
        let range = span_to_range(&r, Span(0, 0));
        assert_eq!(range.start, Position::new(0, 0));
        assert_eq!(range.end, Position::new(0, 0));
    }

    #[test]
    fn every_char_boundary_round_trips() {
        let src = "let é = '😀';\r\nlet ü = 1\n  x";
        let r = rope(src);
        for (byte, c) in src.char_indices() {
            if c == '\r' || c == '\n' {
                continue;
            }
            assert_eq!(
                position_to_byte(&r, byte_to_position(&r, byte)),
                byte,
                "byte {byte} ({c:?})"
            );
        }
        assert_eq!(
            position_to_byte(&r, byte_to_position(&r, src.len())),
            src.len()
        );
    }

    #[test]
    fn span_to_range_maps_both_ends() {
        let src = "let é = 1;\nlet x = é";
        let r = rope(src);
        let start = src.rfind('é').unwrap();
        let range = span_to_range(&r, Span(start, start + 'é'.len_utf8()));
        assert_eq!(range.start, Position::new(1, 8));
        assert_eq!(range.end, Position::new(1, 9));
        // An inverted span is treated as empty at its start.
        let range = span_to_range(&r, Span(7, 2));
        assert_eq!(range.start, range.end);
        assert_eq!(range.start, Position::new(0, 6));
    }

    #[test]
    fn byte_inside_a_multibyte_char_maps_to_its_start() {
        // `é` occupies bytes 4..6; byte 5 is not a char boundary.
        let r = rope("let é = 1");
        assert_eq!(byte_to_position(&r, 5), Position::new(0, 4));
        assert_eq!(byte_to_position(&r, 6), Position::new(0, 5));
    }
}
