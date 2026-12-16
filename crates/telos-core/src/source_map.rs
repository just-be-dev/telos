//! Several [`Source`]s in one span space: the sources of a module graph.
//!
//! Each source gets a base offset, and a span of the linked program is a span of the
//! source whose range contains it, shifted by that base. The first source added has
//! base 0, so a one-source map renders exactly as the source does on its own. Bases
//! are separated by one unused byte, so the end of one source is never the start of
//! the next.

use crate::{Diagnostic, Source, SourceTooLarge, Span};

/// Sources laid out one after another in a single `u32` span space.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceMap {
    /// `(base, source)`, ordered by base.
    files: Vec<(u32, Source)>,
}

impl SourceMap {
    /// An empty map.
    #[must_use]
    pub const fn new() -> Self {
        Self { files: Vec::new() }
    }

    /// The base the next [`add`](Self::add) will use, or `None` if the span space is
    /// exhausted.
    #[must_use]
    pub fn next_base(&self) -> Option<u32> {
        match self.files.last() {
            None => Some(0),
            Some((base, source)) => base.checked_add(source.len())?.checked_add(1),
        }
    }

    /// Add `source` after the others; returns its base.
    ///
    /// # Errors
    ///
    /// [`SourceTooLarge`] (with the total length) if the sources together no longer
    /// fit in `u32` offsets.
    pub fn add(&mut self, source: Source) -> Result<u32, SourceTooLarge> {
        let too_large = |base: u32| SourceTooLarge { len: base as usize + source.len() as usize };
        let base = self.next_base().ok_or_else(|| too_large(u32::MAX))?;
        if base.checked_add(source.len()).is_none() {
            return Err(too_large(base));
        }
        self.files.push((base, source));
        Ok(base)
    }

    /// The sources with their bases, in order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &Source)> {
        self.files.iter().map(|(base, s)| (*base, s))
    }

    /// The number of sources.
    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether the map has no sources.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The source containing linked offset `offset` and the offset within it. An
    /// offset in the gap after a source belongs to that source (its end).
    #[must_use]
    pub fn locate(&self, offset: u32) -> Option<(&Source, u32)> {
        let i = self.files.partition_point(|(base, _)| *base <= offset).checked_sub(1)?;
        let (base, source) = &self.files[i];
        Some((source, (offset - base).min(source.len())))
    }

    /// `span` within its source (its end clamped to that source).
    #[must_use]
    pub fn local(&self, span: Span) -> Option<(&Source, Span)> {
        let (source, start) = self.locate(span.start)?;
        let end = (span.end - (span.start - start)).min(source.len()).max(start);
        Some((source, Span::new(start, end)))
    }

    /// The source name, line and UTF-16 column of a diagnostic's span start, as
    /// [`Diagnostic::js_location`] gives them for one source.
    #[must_use]
    pub fn js_location(&self, diagnostic: &Diagnostic) -> Option<(&str, u32, u32)> {
        let (source, offset) = self.locate(diagnostic.span?.start)?;
        let p = source.position(offset);
        Some((source.name(), p.line, p.utf16_column))
    }

    /// [`Diagnostic::render`] against the source the span falls in. A diagnostic
    /// without a span is rendered against the first source (the entry).
    #[must_use]
    pub fn render(&self, diagnostic: &Diagnostic) -> String {
        let (severity, code, message) = (diagnostic.severity, diagnostic.code, &diagnostic.message);
        match self.js_location(diagnostic) {
            Some((name, line, col)) => {
                format!("{name}:{line}:{col}: {severity}[{code}]: {message}")
            }
            None => {
                let name = self.files.first().map_or("<program>", |(_, s)| s.name());
                format!("{name}: {severity}[{code}]: {message}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Code, Phase};

    const C: Code = Code::new("unknown-name");

    #[test]
    fn spans_render_in_their_own_source() {
        let mut map = SourceMap::new();
        let a = Source::new("main.telos", "fn main() {\n  x\n}\n").expect("small");
        let b = Source::new("lib.telos", "pub fn f() { y }\n").expect("small");
        let a_len = a.len();
        assert_eq!(map.add(a.clone()).expect("fits"), 0);
        let base = map.add(b).expect("fits");
        assert_eq!(base, a_len + 1);
        let in_a = Diagnostic::error(Phase::Check, C, "x").with_span(Span::new(14, 15));
        assert_eq!(map.render(&in_a), in_a.render(&a));
        let in_b =
            Diagnostic::error(Phase::Check, C, "y").with_span(Span::new(base + 13, base + 14));
        assert_eq!(map.render(&in_b), "lib.telos:1:14: error[unknown-name]: y");
        let bare = Diagnostic::error(Phase::Check, C, "z");
        assert_eq!(map.render(&bare), "main.telos: error[unknown-name]: z");
        let (source, local) = map.local(Span::new(base + 13, base + 14)).expect("located");
        assert_eq!((source.name(), local), ("lib.telos", Span::new(13, 14)));
    }
}
