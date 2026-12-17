//! The naming policy every generator follows, so a Telos name becomes the same host
//! name in every target that shares a case convention:
//!
//! 1. **Words.** A Telos name splits into lowercase words at `_`, `/`, `@`, `-`, `.`,
//!    `'` and other non-alphanumeric characters, and at case changes: `restock_all`,
//!    `RestockAll` and `restockAll` all give `restock`, `all`; `HTTPServer` gives
//!    `http`, `server`. Digits stay with the word before them (`utf8`, `v2`).
//! 2. **Case.** The target joins the words in its convention ([`Case`]).
//! 3. **Characters.** Anything but ASCII letters, digits and `_` becomes `_`
//!    (a non-ASCII letter is kept: Rust and TypeScript accept Unicode identifiers);
//!    a name that would start with a digit or be empty gets a leading `_`.
//! 4. **Reserved words.** A result in the target's reserved list gets a trailing `_`
//!    (`type` becomes `type_`; Rust's `r#` cannot spell `self` or `crate`, so one
//!    rule serves every target). [`RUST_RESERVED`] and [`TYPESCRIPT_RESERVED`] are
//!    the lists.
//! 5. **Collisions.** Names that meet in one host scope go through a [`Scope`]:
//!    the first keeps its name, later ones get `_2`, `_3`, ... in the order the
//!    generator claims them (the contract's order, so the result is deterministic).
//! 6. **Declarations of other modules.** [`DeclarationNames`] gives each effect,
//!    type and error of a contract its words: its own name, qualified by its module
//!    id's words only when another declaration the contract holds has the same name
//!    (`Account@ledger` is `Account`, unless the entry module also has an `Account`,
//!    then it is `LedgerAccount`).
//! 7. **Positional fields.** An unnamed constructor field is `_0`, `_1`, ... by
//!    position ([`field`]); the name is used as is, not cased.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::model::Contract;

/// `text` made safe inside a line comment of any target (`//`, `///`, `#`, or a
/// `/** */` line): a control character or a line or paragraph separator (which end
/// a JavaScript comment) is written as a `\u{XXXX}` escape, so a name from outside
/// the language (a module id is a file's stem) cannot end the comment and become
/// code. Block-comment terminators are the target's concern (`*/` in TypeScript).
#[must_use]
pub fn comment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// A case convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    /// `restock_all`.
    Snake,
    /// `RESTOCK_ALL`.
    ScreamingSnake,
    /// `restockAll`.
    Camel,
    /// `RestockAll`.
    Pascal,
    /// `restock-all` (file names).
    Kebab,
}

/// Reserved words of Rust (strict and reserved keywords, and the 2018+ ones).
pub const RUST_RESERVED: &[&str] = &[
    "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if",
    "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "union", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Reserved words of TypeScript and JavaScript (reserved, strict-mode reserved,
/// contextual type keywords) and names a generated module must not shadow.
pub const TYPESCRIPT_RESERVED: &[&str] = &[
    "Array",
    "BigInt",
    "Error",
    "Map",
    "Object",
    "Promise",
    "Set",
    "String",
    "Symbol",
    "any",
    "arguments",
    "as",
    "async",
    "await",
    "bigint",
    "boolean",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "constructor",
    "continue",
    "debugger",
    "declare",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "eval",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "implements",
    "import",
    "in",
    "infer",
    "instanceof",
    "interface",
    "is",
    "keyof",
    "let",
    "module",
    "namespace",
    "never",
    "new",
    "null",
    "number",
    "object",
    "of",
    "package",
    "private",
    "protected",
    "public",
    "readonly",
    "require",
    "return",
    "satisfies",
    "set",
    "static",
    "string",
    "super",
    "switch",
    "symbol",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "unique",
    "unknown",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// The words of a Telos name (rule 1).
#[must_use]
pub fn words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
            continue;
        }
        if c.is_uppercase() && !word.is_empty() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            // `aB` and `1B` start a word; so does the last capital of `HTTPServer`.
            if prev.is_lowercase() || prev.is_numeric() || (prev.is_uppercase() && next_lower) {
                out.push(std::mem::take(&mut word));
            }
        }
        word.extend(c.to_lowercase());
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// `words` joined in `case` (rule 2), without the character and reserved-word rules.
#[must_use]
pub fn join(words: &[String], case: Case) -> String {
    let capital = |w: &str| {
        let mut cs = w.chars();
        cs.next().map_or_else(String::new, |c| c.to_uppercase().chain(cs).collect())
    };
    match case {
        Case::Snake => words.join("_"),
        Case::Kebab => words.join("-"),
        Case::ScreamingSnake => words.join("_").to_uppercase(),
        Case::Pascal => words.iter().map(|w| capital(w)).collect(),
        Case::Camel => words
            .iter()
            .enumerate()
            .map(|(i, w)| if i == 0 { w.clone() } else { capital(w) })
            .collect(),
    }
}

/// A host identifier for a Telos name: rules 1 to 4.
#[must_use]
pub fn identifier(name: &str, case: Case, reserved: &[&str]) -> String {
    from_words(&words(name), case, reserved)
}

/// A host identifier from words: rules 2 to 4.
#[must_use]
pub fn from_words(words: &[String], case: Case, reserved: &[&str]) -> String {
    let joined = join(words, case);
    // Kebab case names files, where `-` is the separator, not an identifier character.
    let keep = |c: char| c.is_alphanumeric() || c == '_' || (case == Case::Kebab && c == '-');
    let mut out: String = joined.chars().map(|c| if keep(c) { c } else { '_' }).collect();
    if out.is_empty() || out.starts_with(|c: char| c.is_numeric()) {
        out.insert(0, '_');
    }
    if reserved.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// The host name of a constructor, payload or error field (rule 7): a named field's
/// identifier, or `_` and its position.
#[must_use]
pub fn field(name: Option<&str>, index: usize, case: Case, reserved: &[&str]) -> String {
    name.map_or_else(|| format!("_{index}"), |n| identifier(n, case, reserved))
}

/// One host scope: names claimed in it never collide (rule 5).
#[derive(Clone, Debug, Default)]
pub struct Scope {
    taken: BTreeSet<String>,
}

impl Scope {
    /// An empty scope.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A scope where `names` are already taken (a harness's own helpers).
    #[must_use]
    pub fn with<S: AsRef<str>>(names: impl IntoIterator<Item = S>) -> Self {
        Self { taken: names.into_iter().map(|s| s.as_ref().to_owned()).collect() }
    }

    /// Claim `name`, or `name_2`, `name_3`, ... when it is taken.
    pub fn claim(&mut self, name: &str) -> String {
        if self.taken.insert(name.to_owned()) {
            return name.to_owned();
        }
        let mut n = 2;
        loop {
            let candidate = format!("{name}_{n}");
            if self.taken.insert(candidate.clone()) {
                return candidate;
            }
            n += 1;
        }
    }

    /// Whether `name` is taken.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.taken.contains(name)
    }
}

/// The words of every declaration of a contract, by key (rule 6).
#[derive(Clone, Debug)]
pub struct DeclarationNames {
    words: BTreeMap<String, Vec<String>>,
}

impl DeclarationNames {
    /// The words of the effects, types and errors of `contract`.
    #[must_use]
    pub fn new(contract: &Contract) -> Self {
        let decls: Vec<(&str, &str, &str)> = contract
            .effects
            .iter()
            .map(|(k, e)| (k.as_str(), e.name.as_str(), e.module.as_str()))
            .chain(
                contract
                    .types
                    .iter()
                    .map(|(k, t)| (k.as_str(), t.name.as_str(), t.module.as_str())),
            )
            .chain(
                contract
                    .errors
                    .iter()
                    .map(|(k, e)| (k.as_str(), e.name.as_str(), e.module.as_str())),
            )
            .collect();
        let mut by_name: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (key, name, _) in &decls {
            by_name.entry(name).or_default().insert(key);
        }
        let mut words_of = BTreeMap::new();
        for (key, name, module) in decls {
            let shared = by_name.get(name).is_some_and(|keys| keys.len() > 1);
            let mut w = Vec::new();
            // A key with `@` is another module's; the entry module's keep their name.
            if shared && key.contains('@') {
                w.extend(words(module));
            }
            w.extend(words(name));
            words_of.insert(key.to_owned(), w);
        }
        Self { words: words_of }
    }

    /// The words of the declaration `key` (a key of `effects`, `types` or `errors`);
    /// the key's own words when the contract does not hold it.
    #[must_use]
    pub fn words(&self, key: &str) -> Vec<String> {
        self.words.get(key).cloned().unwrap_or_else(|| words(key))
    }

    /// The host identifier of the declaration `key`.
    #[must_use]
    pub fn identifier(&self, key: &str, case: Case, reserved: &[&str]) -> String {
        from_words(&self.words(key), case, reserved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_text_cannot_end_a_line_comment() {
        assert_eq!(comment("main"), "main");
        assert_eq!(comment("a\nb\r\u{2028}c\u{7}é"), "a\\u{000A}b\\u{000D}\\u{2028}c\\u{0007}é");
    }

    fn w(name: &str) -> Vec<String> {
        words(name)
    }

    #[test]
    fn names_split_into_words() {
        assert_eq!(w("restock_all"), ["restock", "all"]);
        assert_eq!(w("RestockAll"), ["restock", "all"]);
        assert_eq!(w("restockAll"), ["restock", "all"]);
        assert_eq!(w("HTTPServer"), ["http", "server"]);
        assert_eq!(w("Utf8String"), ["utf8", "string"]);
        assert_eq!(w("Account@ledger"), ["account", "ledger"]);
        assert_eq!(w("geometry/shapes"), ["geometry", "shapes"]);
        assert_eq!(w("'a"), ["a"]);
        assert_eq!(w("__"), Vec::<String>::new());
    }

    #[test]
    fn cases_characters_and_reserved_words() {
        assert_eq!(identifier("restock_all", Case::Pascal, &[]), "RestockAll");
        assert_eq!(identifier("RestockAll", Case::Camel, &[]), "restockAll");
        assert_eq!(identifier("ReadLine", Case::Snake, &[]), "read_line");
        assert_eq!(identifier("ReadLine", Case::ScreamingSnake, &[]), "READ_LINE");
        assert_eq!(identifier("geometry/shapes", Case::Kebab, &[]), "geometry-shapes");
        assert_eq!(identifier("type", Case::Snake, RUST_RESERVED), "type_");
        assert_eq!(identifier("Self", Case::Pascal, RUST_RESERVED), "Self_");
        assert_eq!(identifier("self", Case::Snake, RUST_RESERVED), "self_");
        assert_eq!(identifier("default", Case::Camel, TYPESCRIPT_RESERVED), "default_");
        assert_eq!(identifier("Error", Case::Pascal, TYPESCRIPT_RESERVED), "Error_");
        assert_eq!(identifier("9lives", Case::Snake, &[]), "_9lives");
        assert_eq!(identifier("", Case::Snake, &[]), "_");
        assert_eq!(identifier("größe", Case::Pascal, &[]), "Größe");
        assert_eq!(field(None, 1, Case::Snake, RUST_RESERVED), "_1");
        assert_eq!(field(Some("ref"), 0, Case::Snake, RUST_RESERVED), "ref_");
    }

    #[test]
    fn scopes_number_collisions_in_claim_order() {
        let mut scope = Scope::with(["program"]);
        assert_eq!(scope.claim("program"), "program_2");
        assert_eq!(scope.claim("restock"), "restock");
        assert_eq!(scope.claim("restock"), "restock_2");
        assert_eq!(scope.claim("restock"), "restock_3");
        assert!(scope.contains("restock_2"));
    }
}
