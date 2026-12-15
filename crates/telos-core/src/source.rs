//! Source text, byte spans and line/column positions.
//!
//! Spans are half-open byte ranges into one [`Source`]. Byte offsets are the only
//! positions the frontend stores; [`Source::position`] derives the rest on demand:
//!
//! - `line`: 1-based. Only `\n` ends a line. `\r` is an ordinary column, as in the
//!   TypeScript lexer (`src/lexer.ts`), so CRLF files report the same columns there and here.
//! - `utf8_column`: 1-based byte column, for native tools that index UTF-8.
//! - `utf16_column`: 1-based UTF-16 code-unit column. This is the column JavaScript
//!   string indexing yields and the `col` of the TypeScript reference's `Loc`, so it is
//!   the column every diagnostic renders and every JS-facing API reports.
//! - `utf16_offset`: 0-based UTF-16 offset from the start of the text, the position
//!   unit of CodeMirror and JS `String` APIs. [`Source::offset_from_utf16`] converts back.
//!
//! A tab counts as one column everywhere.

use std::fmt;
use std::ops::Range;

/// A half-open byte range `start..end` into one [`Source`].
///
/// Offsets are `u32`: a [`Source`] is at most `u32::MAX` bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    /// Byte offset of the first byte.
    pub start: u32,
    /// Byte offset one past the last byte.
    pub end: u32,
}

impl Span {
    /// The span `start..end`.
    ///
    /// # Panics
    ///
    /// If `start > end`.
    #[must_use]
    pub const fn new(start: u32, end: u32) -> Self {
        assert!(start <= end, "span start after end");
        Self { start, end }
    }

    /// The empty span at `offset`, for positions such as end of input.
    #[must_use]
    pub const fn empty(offset: u32) -> Self {
        Self { start: offset, end: offset }
    }

    /// Length in bytes.
    #[must_use]
    pub const fn len(self) -> u32 {
        self.end - self.start
    }

    /// Whether the span covers no bytes.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.start == self.end
    }

    /// The smallest span covering both `self` and `other`.
    #[must_use]
    pub fn cover(self, other: Self) -> Self {
        Self { start: self.start.min(other.start), end: self.end.max(other.end) }
    }

    /// The span as a `usize` range, for slicing.
    #[must_use]
    pub fn range(self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// A position derived from a byte offset. See the [module docs](self) for the units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Position {
    /// 0-based byte offset.
    pub offset: u32,
    /// 1-based line.
    pub line: u32,
    /// 1-based column in UTF-8 bytes.
    pub utf8_column: u32,
    /// 1-based column in UTF-16 code units (the JavaScript and TypeScript-reference column).
    pub utf16_column: u32,
    /// 0-based offset in UTF-16 code units from the start of the text.
    pub utf16_offset: u32,
}

/// The text is longer than `u32::MAX` bytes, so spans cannot address it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceTooLarge {
    /// Length of the rejected text in bytes.
    pub len: usize,
}

impl fmt::Display for SourceTooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "source is {} bytes; the limit is {} bytes", self.len, u32::MAX)
    }
}

impl std::error::Error for SourceTooLarge {}

/// Start offsets of each line, in bytes and in UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineIndex {
    /// Byte offset where each line starts; `line_starts[0] == 0`.
    line_starts: Vec<u32>,
    /// UTF-16 offset where each line starts, parallel to `line_starts`.
    utf16_line_starts: Vec<u32>,
    utf16_len: u32,
}

impl LineIndex {
    fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        let mut utf16_line_starts = vec![0];
        let mut utf16: u32 = 0;
        for (i, ch) in text.char_indices() {
            utf16 += len_utf16(ch);
            if ch == '\n' {
                // `text.len() <= u32::MAX` was checked by `Source::new`.
                line_starts.push(to_u32(i + 1));
                utf16_line_starts.push(utf16);
            }
        }
        Self { line_starts, utf16_line_starts, utf16_len: utf16 }
    }

    /// Number of lines; a text ending in `\n` has an empty last line.
    #[must_use]
    pub fn line_count(&self) -> u32 {
        to_u32(self.line_starts.len())
    }

    /// 0-based index of the line containing byte `offset`.
    fn line_of(&self, offset: u32) -> usize {
        self.line_starts.partition_point(|&start| start <= offset) - 1
    }
}

/// A named source text with its line index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    name: String,
    text: String,
    lines: LineIndex,
}

impl Source {
    /// Index `text` under `name` (a path or a label such as `<repl>`).
    ///
    /// # Errors
    ///
    /// [`SourceTooLarge`] if `text` is longer than `u32::MAX` bytes.
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Result<Self, SourceTooLarge> {
        let text = text.into();
        if u32::try_from(text.len()).is_err() {
            return Err(SourceTooLarge { len: text.len() });
        }
        let lines = LineIndex::new(&text);
        Ok(Self { name: name.into(), text, lines })
    }

    /// The name given to [`Source::new`].
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The whole text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Length in bytes.
    #[must_use]
    pub fn len(&self) -> u32 {
        to_u32(self.text.len())
    }

    /// Whether the text is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Length in UTF-16 code units (JavaScript `string.length`).
    #[must_use]
    pub fn utf16_len(&self) -> u32 {
        self.lines.utf16_len
    }

    /// The line index.
    #[must_use]
    pub fn lines(&self) -> &LineIndex {
        &self.lines
    }

    /// The text under `span`, or `None` if it is out of range or splits a character.
    #[must_use]
    pub fn slice(&self, span: Span) -> Option<&str> {
        self.text.get(span.range())
    }

    /// The position of byte `offset`.
    ///
    /// Total: an offset past the end is clamped to the end, and an offset inside a
    /// multi-byte character is moved back to that character's first byte.
    #[must_use]
    pub fn position(&self, offset: u32) -> Position {
        let mut offset = offset.min(self.len());
        while !self.text.is_char_boundary(offset as usize) {
            offset -= 1;
        }
        let line = self.lines.line_of(offset);
        let start = self.lines.line_starts[line];
        let before = &self.text[start as usize..offset as usize];
        let utf16_column: u32 = before.chars().map(len_utf16).sum();
        Position {
            offset,
            line: to_u32(line + 1),
            utf8_column: offset - start + 1,
            utf16_column: utf16_column + 1,
            utf16_offset: self.lines.utf16_line_starts[line] + utf16_column,
        }
    }

    /// The positions of both ends of `span`.
    #[must_use]
    pub fn span_positions(&self, span: Span) -> (Position, Position) {
        (self.position(span.start), self.position(span.end))
    }

    /// The byte offset of a 0-based UTF-16 offset, for positions coming from JavaScript.
    ///
    /// `None` if `utf16_offset` is past the end or falls between the two halves of a
    /// surrogate pair.
    #[must_use]
    pub fn offset_from_utf16(&self, utf16_offset: u32) -> Option<u32> {
        if utf16_offset > self.lines.utf16_len {
            return None;
        }
        let line = self.lines.utf16_line_starts.partition_point(|&s| s <= utf16_offset) - 1;
        let mut byte = self.lines.line_starts[line];
        let mut utf16 = self.lines.utf16_line_starts[line];
        for ch in self.text[byte as usize..].chars() {
            if utf16 >= utf16_offset {
                break;
            }
            utf16 += len_utf16(ch);
            byte += to_u32(ch.len_utf8());
        }
        (utf16 == utf16_offset).then_some(byte)
    }
}

fn len_utf16(ch: char) -> u32 {
    // 1 or 2.
    to_u32(ch.len_utf16())
}

/// Lossless for every offset into a [`Source`], whose length fits in `u32`.
fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(text: &str) -> Source {
        Source::new("t.telos", text).expect("small source")
    }

    /// `(line, utf8_column, utf16_column, utf16_offset)`
    fn pos(s: &Source, offset: u32) -> (u32, u32, u32, u32) {
        let p = s.position(offset);
        (p.line, p.utf8_column, p.utf16_column, p.utf16_offset)
    }

    #[test]
    fn ascii_lines_and_columns() {
        let s = src("ab\ncd");
        assert_eq!(pos(&s, 0), (1, 1, 1, 0));
        assert_eq!(pos(&s, 2), (1, 3, 3, 2)); // the newline itself
        assert_eq!(pos(&s, 3), (2, 1, 1, 3));
        assert_eq!(pos(&s, 5), (2, 3, 3, 5)); // end of input
        assert_eq!(s.lines().line_count(), 2);
    }

    #[test]
    fn empty_source_and_trailing_newline() {
        let s = src("");
        assert_eq!(pos(&s, 0), (1, 1, 1, 0));
        let s = src("a\n");
        assert_eq!(s.lines().line_count(), 2);
        assert_eq!(pos(&s, 2), (2, 1, 1, 2));
    }

    #[test]
    fn multibyte_columns_differ_by_unit() {
        // é: 2 bytes, 1 UTF-16 unit. 😀: 4 bytes, 2 UTF-16 units. 中: 3 bytes, 1 unit.
        let s = src("é😀中x\n😀y");
        let x = s.text().find('x').map(to_u32).expect("x");
        assert_eq!(x, 9);
        assert_eq!(pos(&s, x), (1, 10, 5, 4));
        let y = s.text().find('y').map(to_u32).expect("y");
        assert_eq!(pos(&s, y), (2, 5, 3, 8));
    }

    #[test]
    fn carriage_return_and_tab_are_single_columns() {
        let s = src("a\r\n\tb");
        assert_eq!(pos(&s, 1), (1, 2, 2, 1)); // \r
        assert_eq!(pos(&s, 4), (2, 2, 2, 4)); // b after a tab
    }

    #[test]
    fn position_is_total() {
        let s = src("é");
        assert_eq!(s.position(1).offset, 0, "inside é moves back to its start");
        assert_eq!(s.position(99).offset, 2, "past the end clamps to the end");
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let s = src("a😀\nb é");
        for (offset, _) in s.text().char_indices().chain([(s.text().len(), ' ')]) {
            let p = s.position(to_u32(offset));
            assert_eq!(s.offset_from_utf16(p.utf16_offset), Some(p.offset));
        }
        assert_eq!(s.offset_from_utf16(2), None, "inside the surrogate pair");
        assert_eq!(s.offset_from_utf16(s.utf16_len() + 1), None);
        assert_eq!(s.utf16_len(), 7);
    }

    #[test]
    fn spans() {
        let s = src("let x = 1");
        let x = Span::new(4, 5);
        assert_eq!(s.slice(x), Some("x"));
        assert_eq!(x.cover(Span::new(8, 9)), Span::new(4, 9));
        assert!(Span::empty(3).is_empty());
        assert_eq!(s.slice(Span::new(4, 99)), None);
        let (a, b) = s.span_positions(x);
        assert_eq!((a.utf16_column, b.utf16_column), (5, 6));
    }

    #[test]
    #[should_panic(expected = "span start after end")]
    fn inverted_span_panics() {
        let _ = Span::new(2, 1);
    }
}
