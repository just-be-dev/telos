//! Fixture locations from byte offsets, and back.
//!
//! Fixtures count columns in **Unicode scalar values**. Neither unit that
//! [`telos_core::Position`] reports is that unit: `utf16_column` (the TypeScript lexer's
//! `col`, which the reference runner converts in `toFixtureLoc`) counts a character
//! outside the BMP twice, and `utf8_column` counts every byte. They agree only while the
//! line before the location is ASCII. Adapters therefore report byte [`Span`]s and this
//! module, the one place that converts, counts `char`s.
//!
//! Lines follow [`telos_core::Source`]: only `\n` ends a line; `\r` and tab are one
//! column each.

use telos_core::{Source, Span};

use crate::format::Loc;

/// The fixture location of byte `offset` (clamped to the text and to a char boundary,
/// as [`Source::position`] does).
#[must_use]
pub fn loc_of(source: &Source, offset: u32) -> Loc {
    let pos = source.position(offset);
    let line_start = pos.offset + 1 - pos.utf8_column;
    let before = &source.text()[line_start as usize..pos.offset as usize];
    let scalars = u32::try_from(before.chars().count()).unwrap_or(u32::MAX);
    Loc { line: pos.line, col: scalars.saturating_add(1) }
}

/// The fixture location where `span` starts.
#[must_use]
pub fn loc_of_span(source: &Source, span: Span) -> Loc {
    loc_of(source, span.start)
}

/// The byte offset of fixture location `loc`, or `None` when the line does not exist or
/// the column is past the end of the line (the column just past the last character, the
/// end of the line, is allowed).
#[must_use]
pub fn offset_of(source: &Source, loc: Loc) -> Option<u32> {
    let line_start = nth_line_start(source.text(), loc.line)?;
    let rest = &source.text()[line_start..];
    let line = rest.split('\n').next().unwrap_or("");
    let skip = usize::try_from(loc.col - 1).ok()?;
    let within =
        if skip == line.chars().count() { line.len() } else { line.char_indices().nth(skip)?.0 };
    u32::try_from(line_start + within).ok()
}

fn nth_line_start(text: &str, line: u32) -> Option<usize> {
    if line == 0 {
        return None;
    }
    let mut start = 0;
    for _ in 1..line {
        start += text[start..].find('\n')? + 1;
    }
    Some(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(text: &str) -> Source {
        Source::new("t.telos", text).expect("small source")
    }

    #[test]
    fn ascii_columns_are_offsets_within_the_line() {
        let s = src("let x = 1\n  boom()\n");
        assert_eq!(loc_of(&s, 0), Loc { line: 1, col: 1 });
        assert_eq!(loc_of(&s, 12), Loc { line: 2, col: 3 });
        assert_eq!(offset_of(&s, Loc { line: 2, col: 3 }), Some(12));
    }

    #[test]
    fn columns_count_scalar_values_not_utf16_units_or_bytes() {
        // é is 2 bytes / 1 UTF-16 unit; 😀 is 4 bytes / 2 UTF-16 units. Both are one scalar.
        let text = "x = \"é😀\" + boom\n";
        let s = src(text);
        let at = u32::try_from(text.find("boom").expect("present")).expect("small");
        let pos = s.position(at);
        assert_eq!(pos.utf8_column, 16);
        assert_eq!(pos.utf16_column, 13);
        assert_eq!(loc_of(&s, at), Loc { line: 1, col: 12 });
        assert_eq!(offset_of(&s, Loc { line: 1, col: 12 }), Some(at));
    }

    #[test]
    fn carriage_return_and_tab_are_one_column() {
        let s = src("a\r\n\tb");
        assert_eq!(loc_of(&s, 1), Loc { line: 1, col: 2 });
        assert_eq!(loc_of(&s, 4), Loc { line: 2, col: 2 });
    }

    #[test]
    fn end_of_line_and_out_of_range() {
        let s = src("ab\ncd");
        assert_eq!(offset_of(&s, Loc { line: 1, col: 3 }), Some(2));
        assert_eq!(offset_of(&s, Loc { line: 1, col: 4 }), None);
        assert_eq!(offset_of(&s, Loc { line: 3, col: 1 }), None);
        assert_eq!(loc_of(&s, 99), Loc { line: 2, col: 3 });
    }

    #[test]
    fn round_trips_every_char_boundary() {
        let text = "αβ\n😀x\r\n\t\"é\"";
        let s = src(text);
        for (i, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let offset = u32::try_from(i).expect("small");
            assert_eq!(offset_of(&s, loc_of(&s, offset)), Some(offset), "offset {i}");
        }
    }
}
