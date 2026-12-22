//! Native I/O adapter for the pure formatter in tools/formatter.telos.

use std::io::{self, Write};

use telos::{Family, HostValue, Program};
use telos_core::{Diagnostic, Source};
use telos_syntax::layout;

use crate::cli::{FormatMode, FormatOptions, Io};
use crate::exit::Exit;
use crate::input;

const FORMATTER: &str = include_str!("../../../tools/formatter.telos");

pub(crate) fn format(options: &FormatOptions, io: &mut Io<'_>) -> io::Result<Exit> {
    let formatter_source = Source::new("<formatter>", FORMATTER).expect("bundled source fits");
    let program = match telos::load(&formatter_source) {
        Ok(program) => program,
        Err(error) => {
            writeln!(io.err, "telos: error[formatter]: {error}")?;
            return Ok(Exit::Internal);
        }
    };

    // Compute and validate all outputs before writing any file. A syntax error
    // or formatter refusal in a later file cannot leave earlier files changed.
    let mut changes = Vec::new();
    let mut status = Exit::Ok;
    for file in &options.files {
        let source = match input::read(file, io.stdin) {
            Ok(source) => source,
            Err(reason) => {
                writeln!(io.err, "{}: error[read]: {reason}", input::display_name(file))?;
                status = Exit::Rejected;
                continue;
            }
        };
        let candidate = match formatted(&program, &source) {
            Ok(candidate) => candidate,
            Err(FormatError::Syntax(error)) => {
                writeln!(io.err, "{}", error.render(&source))?;
                status = Exit::Rejected;
                continue;
            }
            Err(FormatError::Internal(reason)) => {
                writeln!(io.err, "{}: error[formatter]: {reason}", source.name())?;
                return Ok(Exit::Internal);
            }
        };
        match options.mode {
            FormatMode::Print => io.out.write_all(candidate.text().as_bytes())?,
            FormatMode::Check if source.text() != candidate.text() => {
                writeln!(io.err, "{}: needs formatting", source.name())?;
                status = Exit::Rejected;
            }
            FormatMode::Write if source.text() != candidate.text() => {
                changes.push((file, source, candidate));
            }
            _ => {}
        }
    }
    if status == Exit::Ok {
        for (file, original, candidate) in changes {
            // Don't overwrite a newer edit made while the formatter ran.
            let current = std::fs::read_to_string(file)?;
            if current == candidate.text() {
                continue;
            }
            if current != original.text() {
                writeln!(io.err, "{file}: error[write]: file changed during formatting")?;
                return Ok(Exit::Io);
            }
            replace(file, candidate.text())?;
        }
    }
    Ok(status)
}

#[derive(Debug)]
enum FormatError {
    Syntax(Diagnostic),
    Internal(String),
}

fn formatted(program: &Program, source: &Source) -> Result<Source, FormatError> {
    let tokens = layout::tokens(source).map_err(FormatError::Syntax)?;
    let tokens = HostValue::List(
        tokens
            .iter()
            .map(|t| {
                HostValue::Record(
                    [
                        ("text".into(), HostValue::string(t.text)),
                        (
                            "role".into(),
                            HostValue::Variant {
                                family: Family::Named("Role".into()),
                                tag: t.role.constructor().into(),
                                fields: Vec::new(),
                            },
                        ),
                        ("breaks".into(), HostValue::int(t.breaks as i64)),
                        ("adjacent".into(), HostValue::Bool(t.adjacent)),
                    ]
                    .into(),
                )
            })
            .collect(),
    );
    let text = match program.call("format", &[tokens]) {
        Ok(HostValue::String(text)) => text,
        result => return Err(FormatError::Internal(format!("{result:?}"))),
    };
    let candidate =
        Source::new(source.name(), text).map_err(|e| FormatError::Internal(e.to_string()))?;
    if !layout::preserves(source, &candidate) {
        return Err(FormatError::Internal(
            "formatting would change syntax or comments; refused".into(),
        ));
    }
    Ok(candidate)
}

/// Write a sibling temporary file, preserving the target's permissions, then
/// replace the original. A failed write must not leave a truncated source.
fn replace(file: &str, text: &str) -> io::Result<()> {
    let path = std::fs::canonicalize(file)?;
    let permissions = path.metadata()?.permissions();
    if permissions.readonly() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "source is read-only"));
    }
    let directory = path.parent().ok_or_else(|| io::Error::other("no parent directory"))?;
    for i in 0..100 {
        let temp = directory.join(format!(".telos-fmt-{}-{i}.tmp", std::process::id()));
        let mut output = match std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)
        {
            Ok(output) => output,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let result = (|| {
            output.set_permissions(permissions)?;
            output.write_all(text.as_bytes())?;
            output.sync_all()?;
            drop(output);
            std::fs::rename(&temp, &path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        return result;
    }
    Err(io::Error::other("could not create a temporary formatter output file"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn formatter() -> Program {
        let source = Source::new("<formatter>", FORMATTER).expect("bundled source");
        telos::load(&source).expect("verified Telos formatter")
    }

    fn format_one(program: &Program, text: &str) -> String {
        let source = Source::new("fixture.telos", text).expect("fixture");
        let out = formatted(program, &source).expect("format");
        let twice = formatted(program, &out).expect("format again");
        assert_eq!(out.text(), twice.text(), "not idempotent:\n{text}");
        out.text().into()
    }

    #[test]
    fn contextual_constructors() {
        assert_eq!(
            format_one(&formatter(), "fn f(x:State){x==.Ready ? .Done ?? .Waiting(.Ready)}"),
            "fn f(x: State) {\n    x == .Ready ? .Done ?? .Waiting(.Ready)\n}\n"
        );
    }

    #[test]
    fn closure_only_calls() {
        let program = formatter();
        assert_eq!(
            format_one(&program, "fn f(){ui.h1() { ui.text(1) }\non(\n) fn(x) { x }}"),
            "fn f() {\n    ui.h1 { ui.text(1) }\n    on fn(x) { x }\n}\n"
        );
        let keep =
            "fn f() {\n    while ready() {}\n    factory()() {}\n    g(1) {}\n    g()\n    {}\n}\n";
        assert_eq!(format_one(&program, keep), keep);
        assert!(format_one(&program, "fn f(){ g( // retain\n) {} }").contains("// retain"));
    }

    #[test]
    fn one_line_blocks() {
        let program = formatter();
        for (body, expected) in [
            ("apply(fn(n){n+1}, 1)", "    apply(fn(n) { n + 1 }, 1)\n"),
            (
                "match x {\nNone=>{going=false}\n}",
                "    match x {\n        None => { going = false }\n    }\n",
            ),
            ("{ name: 1, get: fn(s) { s } }", "    { name: 1, get: fn(s) { s } }\n"),
            ("fn(n) { n > 0 ? { None } ?? { n } }", "    fn(n) { n > 0 ? { None } ?? { n } }\n"),
            // A line break anywhere inside gives both braces their own lines.
            ("fn(n) { n\n}", "    fn(n) {\n        n\n    }\n"),
            ("fn { g(1,\n2) }", "    fn {\n        g(1,\n            2)\n    }\n"),
            ("fn { // why\n1 }", "    fn { // why\n        1\n    }\n"),
            // Each branch keeps its own layout.
            ("a ? { 1 } ?? {\n2 }", "    a ? { 1 } ?? {\n        2\n    }\n"),
        ] {
            // The body of a declaration always has its own lines.
            let input = format!("fn f() {{ {body} }}");
            assert_eq!(
                format_one(&program, &input),
                format!("fn f() {{\n{expected}}}\n"),
                "{body}"
            );
        }
    }

    #[test]
    fn leading_bars() {
        let program = formatter();
        for (input, expected) in [
            ("type T = | A(Int) | B", "type T = A(Int) | B\n"),
            ("type T = A(Int) | B", "type T = A(Int) | B\n"),
            ("pub opaque type T<X> =|A(X)", "pub opaque type T<X> = A(X)\n"),
            ("type T = | ..U | A", "type T = ..U | A\n"),
            // A lone name without its bar would be an alias.
            ("type T = | A", "type T = | A\n"),
            ("type T = A", "type T = A\n"),
            ("type T =\n| A", "type T =\n    | A\n"),
            ("type T =\n| A | B", "type T =\n    | A | B\n"),
            // One alternative on its own line puts the first there too.
            ("type T = | A\n| B", "type T =\n    | A\n    | B\n"),
            ("type T = A // a\n| B // b", "type T =\n    | A // a\n    | B // b\n"),
            // The layout of one declaration does not reach its neighbours.
            (
                "type T = | A | B\ntype U = | C\ntype V = | D\n| E",
                "type T = A | B\ntype U = | C\ntype V =\n    | D\n    | E\n",
            ),
            ("type T = // why\n| A | B", "type T = // why\n    | A | B\n"),
            ("effect E = | Go(Int) -> Int | Stop", "effect E = Go(Int) -> Int | Stop\n"),
            ("effect E = | Stop", "effect E = Stop\n"),
            ("effect E = Go\n| Stop", "effect E =\n    | Go\n    | Stop\n"),
            ("error E = | A | ..B", "error E = A | ..B\n"),
            ("error E =\nA\n| B", "error E =\n    | A\n    | B\n"),
            (
                "machine m() {\neffect = | Go\nstate = | On | Off(n: Int)\ninitial On\n_, Go => On\n}",
                "machine m() {\n    effect = Go\n    state = On | Off(n: Int)\n    initial On\n    _, Go => On\n}\n",
            ),
        ] {
            assert_eq!(format_one(&program, input), expected, "{input}");
        }
        // Dropping this bar would leave the name on a line of its own.
        assert!(format_one(&program, "type T = | // why\nA | B").contains("= | // why\n"));
    }

    // Regression for the report from the std/cli work (telos-172): a trailing
    // closure whose body has several lines lost its indentation. Every body
    // line sits one level below the line that opens the closure, whatever the
    // context, and the closing brace returns to that line's level.
    #[test]
    fn multiline_trailing_closures() {
        let program = formatter();
        // Unindented input: the formatter alone decides every level.
        let flat = r#"fn main() {
let a = apply() fn(n) {
let m = n + 1
m
}
let b = twice(1) fn(n: Int) -> Int {
// kept
twice(n) fn(k) {
let j = k + 1
j
}
}
let c =
apply fn(n) {
let m = n
m
}
let d = 1
|> twice fn(n) {
let m = n
m
}
let e = [
twice(1) fn(n) {
let m = n
m
},
]
let f = match a {
1 => apply fn(n) {
let m = n
m
}
_ => twice(
1,
fn(n) {
let m = n
m
},
)
}
let g = cli.command("hello", "Say hello", [name]) fn(m: cli.Matches) {
let who = cli.text(m, "name") ?? ""
cli.print(who)
}
}
"#;
        let expected = r#"fn main() {
    let a = apply fn(n) {
        let m = n + 1
        m
    }
    let b = twice(1) fn(n: Int) -> Int {
        // kept
        twice(n) fn(k) {
            let j = k + 1
            j
        }
    }
    let c =
        apply fn(n) {
            let m = n
            m
        }
    let d = 1
        |> twice fn(n) {
            let m = n
            m
        }
    let e = [
        twice(1) fn(n) {
            let m = n
            m
        },
    ]
    let f = match a {
        1 => apply fn(n) {
            let m = n
            m
        }
        _ => twice(
            1,
            fn(n) {
                let m = n
                m
            },
        )
    }
    let g = cli.command("hello", "Say hello", [name]) fn(m: cli.Matches) {
        let who = cli.text(m, "name") ?? ""
        cli.print(who)
    }
}
"#;
        assert_eq!(format_one(&program, flat), expected);
        assert_eq!(format_one(&program, expected), expected);
    }

    #[test]
    fn formatter_golden_cases() {
        let program = formatter();
        assert_eq!(
            format_one(&program, "fn f(){let g=fn{1}\napply() fn(x){x+g()}}"),
            "fn f() {\n    let g = fn { 1 }\n    apply fn(x) { x + g() }\n}\n"
        );
        assert_eq!(
            format_one(&program, "fn f(x:Int?){(x?>0 ? -1 ?? x?, 7 ?> x? > 1)}"),
            "fn f(x: Int?) {\n    (x? > 0 ? -1 ?? x?, 7 ?> x? > 1)\n}\n"
        );
        assert_eq!(
            format_one(&program, "\n\tfn main ( ) { 1+2 }\n\n"),
            "fn main() {\n    1 + 2\n}\n"
        );
        assert_eq!(
            format_one(
                &program,
                r#"import missing/module .{a,B}
effect E<T> =
    |get(x:T)->Int
"#
            ),
            "import missing/module.{a, B}\neffect E<T> =\n    | get(x: T) -> Int\n"
        );
        assert_eq!(
            format_one(&program, "fn main(){\nmut n= - 5\nn+=2\nn<0 ? { n..-1 } ?? {1..n}\n}"),
            "fn main() {\n    mut n = -5\n    n += 2\n    n < 0 ? { n..-1 } ?? { 1..n }\n}\n"
        );
        assert_eq!(
            format_one(
                &program,
                r#"fn f(x:List<List<Int>>) -> Int
requires E< Int >{
let y={a: [1,2],b: x [0]}
Protocol<Int>.request("a") ?? x?.a
}"#
            ),
            "fn f(x: List<List<Int>>) -> Int\n    requires E<Int> {\n    let y = { a: [1, 2], b: x[0] }\n    Protocol<Int>.request(\"a\") ?? x?.a\n}\n"
        );
        assert_eq!(
            format_one(
                &program,
                " // heading\r\nfn f(){// inside\r\n\"// \\{x} {name}\"  // café\r\n}\r\n\r\n// tail"
            ),
            "// heading\nfn f() { // inside\n    \"// \\{x} {name}\" // café\n}\n\n// tail\n"
        );
        // A wrapped return type is a continuation like a wrapped requires
        // clause; the body after it is indented from the declaration.
        assert_eq!(
            format_one(
                &program,
                "fn f(x: Int)\n-> Int\nrequires E\n{\nx\n}\nfn g()\n-> Int {\n1\n}"
            ),
            "fn f(x: Int)\n    -> Int\n    requires E\n{\n    x\n}\nfn g()\n    -> Int {\n    1\n}\n"
        );
        // Every machine state alternative is a variant line, not only the first.
        assert_eq!(
            format_one(
                &program,
                "machine m() for E {\nstate =\n| A\n| B(n: Int)\ninitial A\nA, Go => B(1)\n}"
            ),
            "machine m() for E {\n    state =\n        | A\n        | B(n: Int)\n    initial A\n    A, Go => B(1)\n}\n"
        );
        // A line starting with `<-` or `given` continues the expression above.
        assert_eq!(
            format_one(&program, "fn f() {\nlet a = g()\n<- retry(3)\nh()\ngiven c()\n}"),
            "fn f() {\n    let a = g()\n        <- retry(3)\n    h()\n        given c()\n}\n"
        );
        assert_eq!(format_one(&program, "  \r\n\t"), "");
        assert_eq!(format_one(&program, " // only comment"), "// only comment\n");
    }

    #[test]
    fn formats_its_own_source() {
        assert_eq!(format_one(&formatter(), FORMATTER), FORMATTER);
    }

    #[test]
    fn all_syntactically_valid_corpus_files_round_trip() {
        fn walk(program: &Program, dir: &Path, count: &mut usize) {
            for entry in std::fs::read_dir(dir).expect("corpus directory") {
                let path = entry.expect("directory entry").path();
                if path.is_dir() {
                    walk(program, &path, count);
                } else if path.extension().is_some_and(|e| e == "telos") {
                    let text = std::fs::read_to_string(&path).expect("Telos fixture");
                    let source =
                        Source::new(path.display().to_string(), text).expect("fixture fits");
                    // Negative parser fixtures are expected to be refused. A
                    // type error, unresolved module, etc. is not a syntax error.
                    let once = match formatted(program, &source) {
                        Ok(out) => out,
                        Err(FormatError::Syntax(_)) => continue,
                        Err(error) => panic!("{}: {error:?}", source.name()),
                    };
                    let twice = formatted(program, &once).expect("formatted corpus item parses");
                    assert_eq!(once.text(), twice.text(), "{}", source.name());
                    *count += 1;
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let program = formatter();
        let mut count = 0;
        for dir in
            ["examples", "std", "test", "conformance", "tools", "crates/telos-cli/tests/fixtures"]
        {
            walk(&program, &root.join(dir), &mut count);
        }
        assert!(count > 300, "only {count} fixtures found");
    }
}
