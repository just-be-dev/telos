//! `Source::position` reports the same line and column as the TypeScript lexer for
//! every token in `fixtures/js-positions.txt` (which `test/rust-positions.test.ts`
//! keeps in sync with `src/lexer.ts`).

use telos_core::Source;

/// Decode the fixture's JSON string subset: `"..."` with `\n \r \t \" \\`.
fn unquote(quoted: &str) -> String {
    let inner = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')).expect("quoted");
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next() {
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('"') => '"',
            Some('\\') => '\\',
            other => panic!("unsupported escape {other:?}"),
        });
    }
    out
}

#[test]
fn positions_match_the_typescript_lexer() {
    let fixture = include_str!("fixtures/js-positions.txt");
    let mut source: Option<Source> = None;
    let mut checked = 0;
    for line in fixture.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        if let Some(quoted) = line.strip_prefix("source ") {
            source = Some(Source::new("<fixture>", unquote(quoted)).expect("small"));
            continue;
        }
        let fields: Vec<u32> = line
            .strip_prefix("token ")
            .expect("source or token line")
            .split(' ')
            .map(|n| n.parse().expect("number"))
            .collect();
        let [offset, line_no, col] = fields[..] else { panic!("bad token line {line}") };
        let s = source.as_ref().expect("a source line first");
        let p = s.position(offset);
        assert_eq!(p.offset, offset, "{line} is a char boundary in {:?}", s.text());
        assert_eq!((p.line, p.utf16_column), (line_no, col), "{line} in {:?}", s.text());
        assert_eq!(s.offset_from_utf16(p.utf16_offset), Some(offset));
        checked += 1;
    }
    assert!(checked >= 30, "fixture lost its cases ({checked} tokens)");
}
