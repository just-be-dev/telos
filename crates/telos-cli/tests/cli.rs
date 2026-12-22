//! Smoke tests of the `telos` binary over the scripts in `tests/fixtures`: output,
//! streams and exit statuses, positive and negative.

#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Output {
    code: i32,
    out: String,
    err: String,
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// Run `telos args...` in `tests/fixtures`, with `stdin` as standard input.
fn telos_with(args: &[&str], stdin: &str) -> Output {
    telos_in(&fixtures(), args, stdin)
}

/// Run `telos args...` in `dir`, with `stdin` as standard input.
fn telos_in(dir: &std::path::Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_telos"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    Output {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

fn telos(args: &[&str]) -> Output {
    telos_with(args, "")
}

#[track_caller]
fn expect(output: &Output, code: i32, out: &str, err: &str) {
    assert_eq!(
        (output.code, output.out.as_str(), output.err.as_str()),
        (code, out, err),
        "\nstdout:\n{}\nstderr:\n{}",
        output.out,
        output.err
    );
}

// ---- check: the format and statuses of src/check/cli.ts ----

#[test]
fn check_verifies_and_prints_types() {
    expect(&telos(&["check", "effects.telos"]), 0, "effects.telos: verified\n", "");
    let typed = telos(&["check", "--types", "effects.telos"]);
    expect(&typed, 0, "  ask: fn() -> Int\n  main: fn() -> Int\neffects.telos: verified\n", "");
}

#[test]
fn check_reports_rejections_on_stdout() {
    expect(
        &telos(&["check", "rejected.telos"]),
        1,
        "rejected.telos:1:20: error[unknown-name]: Unknown name missing\nrejected.telos: rejected\n",
        "",
    );
    expect(
        &telos(&["check", "syntax.telos"]),
        1,
        "syntax.telos:2:1: error[syntax]: Unexpected end of input\nsyntax.telos: rejected\n",
        "",
    );
    let missing = telos(&["check", "missing.telos"]);
    assert_eq!(missing.code, 1);
    assert!(missing.out.starts_with("missing.telos: error[read]: "), "{}", missing.out);
}

#[test]
fn check_incomplete_needs_allow_incomplete() {
    let out = "incomplete.telos:12:15: incomplete[unchecked]: Cannot tell which effect's Get \
               this selects; annotate the receiver with its effect\nincomplete.telos: incomplete\n";
    expect(&telos(&["check", "incomplete.telos"]), 2, out, "");
    expect(&telos(&["check", "--allow-incomplete", "incomplete.telos"]), 0, out, "");
}

#[test]
fn check_takes_the_worst_status_of_all_files() {
    let both = telos(&["check", "--allow-incomplete", "incomplete.telos", "rejected.telos"]);
    assert_eq!(both.code, 1);
    assert!(
        both.out.contains("incomplete.telos: incomplete\nrejected.telos:1:20: ")
            && both.out.ends_with("rejected.telos: rejected\n"),
        "{}",
        both.out
    );
    assert_eq!(telos(&["check", "pure.telos", "incomplete.telos"]).code, 2);
}

#[test]
fn check_reads_standard_input() {
    expect(
        &telos_with(&["check", "-"], "fn main() -> Int { nope }\n"),
        1,
        "<stdin>:1:20: error[unknown-name]: Unknown name nope\n<stdin>: rejected\n",
        "",
    );
}

// ---- run: pure entries ----

#[test]
fn run_calls_main_by_default() {
    expect(&telos(&["run", "pure.telos"]), 0, "42\n", "");
}

#[test]
fn run_passes_exact_arguments() {
    let big = "123456789012345678901234567890";
    expect(
        &telos(&["run", "--entry", "add", "pure.telos", big, "-1"]),
        0,
        "123456789012345678901234567889\n",
        "",
    );
    expect(&telos(&["run", "--entry=negate", "pure.telos", "true"]), 0, "false\n", "");
    expect(
        &telos(&["run", "--entry", "echo", "pure.telos", "\"a \\\"b\\\"\""]),
        0,
        "\"a \\\"b\\\"\"\n",
        "",
    );
    expect(
        &telos(&["run", "--entry", "swap", "pure.telos", "(1, \"a\")", "Some(None)"]),
        0,
        "(Some(None), (1, \"a\"))\n",
        "",
    );
}

#[test]
fn run_reads_standard_input() {
    expect(&telos_with(&["run", "-", "6"], "fn main(n: Int) -> Int { n * 7 }\n"), 0, "42\n", "");
}

#[test]
fn an_err_result_prints_and_exits_3() {
    expect(&telos(&["run", "--entry", "find", "pure.telos", "\"a\""]), 0, "Ok(1)\n", "");
    expect(
        &telos(&["run", "--entry", "find", "pure.telos", "\"b\""]),
        3,
        "Err(NotFound(\"b\"))\n",
        "",
    );
}

#[test]
fn a_defect_exits_4() {
    let deep = telos(&["run", "--entry", "deep", "pure.telos", "0"]);
    assert_eq!(deep.code, 4, "{}", deep.err);
    assert_eq!(deep.out, "");
    assert!(deep.err.starts_with("pure.telos: error[frame-limit]: "), "{}", deep.err);
}

#[test]
fn host_contract_errors_exit_64() {
    for (args, err) in [
        (&["run", "--entry", "nope", "pure.telos"][..], "No function named nope"),
        (&["run", "--entry", "add", "pure.telos", "1"], "add expects 2 argument(s), got 1"),
        (
            &["run", "--entry", "add", "pure.telos", "1", "\"x\""],
            "Expected Int for argument b of add, got \"x\"",
        ),
    ] {
        expect(&telos(args), 64, "", &format!("pure.telos: error[host-call]: {err}\n"));
    }
    let literal = telos(&["run", "--entry", "echo", "pure.telos", "hello"]);
    assert_eq!(literal.code, 64);
    assert!(
        literal.err.starts_with(
            "telos: argument 1 `hello`: `hello` is not a literal; write a String in double \
             quotes, e.g. '\"hello\"'\nusage: "
        ),
        "{}",
        literal.err
    );
}

#[test]
fn granted_effects_reach_the_host_and_are_answered_from_stdin() {
    expect(&telos(&["run", "effects.telos"]), 0, "1\n", "");
    expect(
        &telos_with(&["run", "--grant", "Ask", "--entry", "ask", "effects.telos"], "41\n"),
        0,
        "? Ask.Question()\n41\n",
        "",
    );
    // A machine counts inside the run; Console goes to the host, answers are typed.
    let host =
        telos_with(&["run", "--grant=Console", "host.telos", "2"], "40\n\"x\"\nnope\n2\n()\n");
    expect(
        &host,
        0,
        "? Console.Read(\"number\")\n? Console.Read(\"number\")\n? Console.Read(\"number\")\n\
         ? Console.Read(\"number\")\n? Console.Show(\"done\")\n42\n",
        "telos: answer refused: Expected Int for answer to Console.Read, got \"x\"\n\
         telos: answer refused: answer `nope`: `nope` is not a literal; write a String in \
         double quotes, e.g. '\"nope\"'\n",
    );
}

// Provisional: audit decisions P2, P6, P7, P9.
#[test]
fn floats_lists_and_loops_run_checked() {
    expect(&telos(&["run", "--entry", "mean", "loops.telos", "[1.5, 2.5, -1.0]"]), 0, "1.0\n", "");
    expect(
        &telos(&["run", "--entry", "halves", "loops.telos", "[7, -7, 0]"]),
        0,
        "[3, -3, 0]\n",
        "",
    );
    expect(
        &telos(&["run", "--entry", "halves", "loops.telos", "[1, 2.0]"]),
        64,
        "",
        "loops.telos: error[host-call]: Expected Int for argument items of halves, got 2.0\n",
    );
    // `break` after the host refuses the third item; the machine kept 1 + 2.
    let run = telos_with(
        &["run", "--grant", "Console", "--entry", "approved", "loops.telos", "[1, 2, 3, 4]"],
        "true\ntrue\nfalse\n",
    );
    expect(
        &run,
        0,
        "? Console.Approve(\"add 1?\")\n? Console.Approve(\"add 2?\")\n\
         ? Console.Approve(\"add 3?\")\n3\n",
        "",
    );
}

#[test]
fn the_end_of_input_cancels_a_pending_request() {
    expect(
        &telos_with(&["run", "--grant", "Console", "host.telos", "2"], "40\n"),
        5,
        "? Console.Read(\"number\")\n? Console.Read(\"number\")\n",
        "host.telos: cancelled: standard input ended while a request was pending\n",
    );
}

#[test]
fn ungranted_and_undeclared_capabilities_are_host_errors() {
    // The checked requirement row is enforced before any script code runs.
    expect(
        &telos(&["run", "--entry", "ask", "effects.telos"]),
        64,
        "",
        "effects.telos: error[host-call]: ask requires Ask, which the host does not provide\n",
    );
    expect(
        &telos(&["run", "--grant", "Nope", "host.telos", "1"]),
        64,
        "",
        "host.telos: error[host-call]: Capability Nope is not an effect declared by the script\n",
    );
    let stdin = telos(&["run", "--grant", "Ask", "-"]);
    assert_eq!(stdin.code, 64);
    assert!(stdin.err.starts_with("telos: standard input (-) cannot be both"), "{}", stdin.err);
}

#[test]
fn only_verified_programs_run() {
    expect(
        &telos(&["run", "rejected.telos"]),
        1,
        "",
        "rejected.telos:1:20: error[unknown-name]: Unknown name missing\nrejected.telos: rejected\n",
    );
    expect(
        &telos(&["run", "syntax.telos"]),
        1,
        "",
        "syntax.telos:2:1: error[syntax]: Unexpected end of input\nsyntax.telos: rejected\n",
    );
    let incomplete = telos(&["run", "incomplete.telos"]);
    assert_eq!((incomplete.code, incomplete.out.as_str()), (2, ""));
    assert!(incomplete.err.ends_with("incomplete.telos: incomplete\n"), "{}", incomplete.err);
    // A written requirement row is checked at load, and a program within it runs.
    expect(&telos(&["run", "requires.telos"]), 0, "1\n", "");
    expect(
        &telos_with(
            &["run", "--grant", "Approval", "--entry", "review", "requires.telos", "\"ok\""],
            "true\n",
        ),
        0,
        "? Approval.Wait(\"ok\")\ntrue\n",
        "",
    );
    let missing = telos(&["run", "missing.telos"]);
    assert_eq!(missing.code, 1);
    assert!(missing.err.starts_with("missing.telos: error[read]: "), "{}", missing.err);
}

// ---- the command line ----

#[test]
fn usage_and_help() {
    let none = telos(&[]);
    assert_eq!((none.code, none.out.as_str()), (64, ""));
    assert!(none.err.starts_with("telos: no command\nusage: telos check"), "{}", none.err);
    assert_eq!(telos(&["check", "--fast", "pure.telos"]).code, 64);
    let help = telos(&["help"]);
    assert_eq!((help.code, help.err.as_str()), (0, ""));
    assert!(help.out.contains("exit status:"), "{}", help.out);
    expect(
        &telos(&["--version"]),
        0,
        &format!("telos {} (std 0.4.0)\n", env!("CARGO_PKG_VERSION")),
        "",
    );
}

#[test]
fn records_unions_and_options_are_literals_checked_by_their_declared_types() {
    for (args, out) in [
        (&["area", "Circle(2.0)"][..], "4.0"),
        (&["area", "Rect(2.0, 1.5)"], "3.0"),
        (&["shift", "{ y: 5, x: 1 }", "Some(9)"], "{ x: 10, y: 5 }"),
        (&["shift", "{ x: 1, y: 5 }", "None"], "{ x: 2, y: 5 }"),
        (&["door", "Door.Open"], "Door.Open"),
        (&["door", "Closed"], "Closed"),
        (&["leaves", "Node(Leaf(1), Node(Leaf(2), Leaf(3)))"], "3"),
    ] {
        let mut all = vec!["run", "--entry", args[0], "data.telos"];
        all.extend(&args[1..]);
        expect(&telos(&all), 0, &format!("{out}\n"), "");
    }
    for (args, err) in [
        (&["area", "Circle(2)"][..], "Expected Float for argument s of area, got 2"),
        (&["area", "Rect(2.0)"], "Rect takes 2 field(s), got 1"),
        (&["area", "Leaf(1)"], "Expected Shape for argument s of area, got Leaf(1) of Tree"),
        (&["shift", "{ x: 1 }", "None"], "Expected field y in argument p of shift, got { x: 1 }"),
        (&["shift", "{ x: 1, y: 2 }", "3"], "Expected Option<Int> for argument by of shift, got 3"),
        (&["door", "Valve.Open"], "Expected Door for argument d of door, got Open of Valve"),
        (
            &["leaves", "Node(Leaf(1), Leaf(\"x\"))"],
            "Expected Int for argument t of leaves, got \"x\"",
        ),
    ] {
        let mut all = vec!["run", "--entry", args[0], "data.telos"];
        all.extend(&args[1..]);
        expect(&telos(&all), 64, "", &format!("data.telos: error[host-call]: {err}\n"));
    }
    let ambiguous = telos(&["run", "--entry", "door", "data.telos", "Open"]);
    assert_eq!(ambiguous.code, 64);
    assert!(
        ambiguous.err.starts_with(
            "telos: argument 1 `Open`: Open is ambiguous: write Door.Open or Valve.Open\n"
        ),
        "{}",
        ambiguous.err
    );
}

#[test]
fn printed_values_read_back_exactly() {
    // Escapes (including `\{`, which would otherwise start an interpolation) and Floats
    // without an exponent: what `run` prints is a literal of the same value.
    let text = r#""say \"hi\"\n\t\\ \{ok}""#;
    expect(&telos(&["run", "--entry", "echo", "data.telos", text]), 0, &format!("{text}\n"), "");
    for x in ["100000000000000000000000.0", "0.30000000000000004", "-0.0", "0.000001"] {
        expect(&telos(&["run", "--entry", "same", "data.telos", x]), 0, &format!("{x}\n"), "");
    }
}

#[test]
fn host_replies_are_typed_literals() {
    let run = telos_with(
        &["run", "--grant", "Ask", "--entry", "survey", "data.telos"],
        "Dot(1)\nRect(2.0, 3.0)\n{ x: 3, y: 4 }\nSome({ x: 3, y: 4 })\nErr(Busy)\nErr(Down(\"x\"))\n\
         Err(Down(7))\n",
    );
    expect(
        &run,
        0,
        "? Ask.Shape(\"say \\\"hi\\\" \\{ok}\")\n? Ask.Shape(\"say \\\"hi\\\" \\{ok}\")\n\
         ? Ask.Where({ x: 1, y: 2 })\n? Ask.Where({ x: 1, y: 2 })\n? Ask.Lookup(\"k\")\n\
         ? Ask.Lookup(\"k\")\n? Ask.Lookup(\"k\")\n\
         (Rect(2.0, 3.0), Some({ x: 3, y: 4 }), Err(Down(7)))\n",
        "telos: answer refused: Dot takes 0 field(s), got 1\n\
         telos: answer refused: Expected Option<Point> for answer to Ask.Where, \
         got { x: 3, y: 4 }\n\
         telos: answer refused: answer `Err(Busy)`: No constructor or error named Busy\n\
         telos: answer refused: Expected Int for answer to Ask.Lookup, got \"x\"\n",
    );
}

// ---- modules (spec §11.5): the CLI host resolves imports next to the entry ----

fn examples(path: &str) -> String {
    format!("{}/../../examples/modules/{path}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn module_examples_check_and_run() {
    for (file, value) in [
        ("counter/main.telos", "(10, 11)"),
        ("shapes/main.telos", "(Ok(7), 3, 3, -2)"),
        ("plugin-loading.telos", "(\"hello\", \"hello!\", \"cannot load absent: missing\")"),
    ] {
        let path = examples(file);
        expect(&telos(&["run", &path]), 0, &format!("{value}\n"), "");
        expect(&telos(&["check", &path]), 0, &format!("{path}: verified\n"), "");
    }
}

#[test]
fn a_bare_entry_file_name_resolves_imports_in_the_working_directory() {
    // `main.telos` and `./main.telos` name one root, the working directory.
    let counter = PathBuf::from(examples("counter"));
    for entry in ["main.telos", "./main.telos"] {
        expect(&telos_in(&counter, &["run", entry], ""), 0, "(10, 11)\n", "");
        expect(&telos_in(&counter, &["check", entry], ""), 0, &format!("{entry}: verified\n"), "");
    }
    // Containment holds for a bare name too: a link out of the root does not resolve.
    #[cfg(unix)]
    {
        let dir = std::env::temp_dir().join(format!("telos-cli-bare-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        let outside = std::env::temp_dir()
            .join(format!("telos-cli-bare-outside-{}.telos", std::process::id()));
        std::fs::write(&outside, "pub fn x() { 1 }\n").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("lib/escape.telos")).unwrap();
        std::fs::write(dir.join("main.telos"), "import lib/escape\nfn main() { escape.x() }\n")
            .unwrap();
        let out = telos_in(&dir, &["check", "main.telos"], "");
        assert_eq!(out.code, 1);
        assert!(
            out.out.contains(
                "main.telos:1:8: error[unresolved-module]: cannot resolve module lib/escape: \
                 ./lib/escape.telos is outside ."
            ),
            "{}",
            out.out
        );
        std::fs::remove_file(&outside).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn an_imported_effect_is_granted_by_module_and_name() {
    let dir = fixtures().join("modules");
    let run = |args: &[&str], stdin: &str| telos_in(&dir, args, stdin);
    // The module path, or the linked name; requests print the module path.
    for grant in ["io.Ask", "Ask@io"] {
        expect(
            &run(&["run", "--grant", grant, "main.telos"], "41\n"),
            0,
            "? io.Ask.Question()\n42\n",
            "",
        );
    }
    expect(
        &run(
            &["run", "--grant=a/util.Log", "--grant=b/util.Log", "--entry", "logged", "main.telos"],
            "1\n2\n",
        ),
        0,
        "? a/util.Log.Note(1)\n? b/util.Log.Note(2)\n2\n",
        "",
    );
    // The last segment selects a module only when it names exactly one.
    expect(
        &run(&["run", "--grant", "util.Log", "--entry", "logged", "main.telos"], ""),
        64,
        "",
        "main.telos: error[host-call]: Capability util.Log is ambiguous: it could be \
         a/util.Log or b/util.Log; write the module path\n",
    );
    // Nothing is granted implicitly: a plain name does not reach into a module.
    expect(
        &run(&["run", "--grant", "Ask", "main.telos"], ""),
        64,
        "",
        "main.telos: error[host-call]: Capability Ask is not an effect declared by the \
         script; an imported effect is granted as io.Ask\n",
    );
    expect(
        &run(&["run", "main.telos"], ""),
        64,
        "",
        "main.telos: error[host-call]: main requires io.Ask, which the host does not provide\n",
    );
    expect(
        &run(&["run", "--grant", "a/util.Log", "--entry", "logged", "main.telos"], ""),
        64,
        "",
        "main.telos: error[host-call]: logged requires util.Log, which the host does not provide\n",
    );
}

#[test]
fn module_errors_name_the_file_they_are_in() {
    let dir = std::env::temp_dir().join(format!("telos-cli-modules-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("lib/util.telos", "fn hidden() { 1 }\npub fn f() -> Int { \"no\" }\n");
    write("bad.telos", "import lib/util\nfn main() { util.f() }\n");
    write("private.telos", "import lib/util.{hidden}\nfn main() { 1 }\n");
    write("missing.telos", "import lib/nothing\nfn main() { 1 }\n");
    let path = |name: &str| dir.join(name).display().to_string();
    let util = path("lib/util.telos");
    expect(
        &telos(&["check", &path("bad.telos")]),
        1,
        &format!(
            "{util}:2:19: error[type-mismatch]: f returns: expected Int, found String\n{}: rejected\n",
            path("bad.telos")
        ),
        "",
    );
    expect(
        &telos(&["run", &path("private.telos")]),
        1,
        "",
        &format!(
            "{0}:1:18: error[private-member]: hidden is private to module lib/util\n{0}: rejected\n",
            path("private.telos")
        ),
    );
    let out = telos(&["check", &path("missing.telos")]);
    assert_eq!(out.code, 1);
    assert!(
        out.out
            .contains(":1:8: error[unresolved-module]: cannot resolve module lib/nothing: no file"),
        "{}",
        out.out
    );
    // A symbolic link that leaves the root does not resolve.
    #[cfg(unix)]
    {
        let outside = std::env::temp_dir()
            .join(format!("telos-cli-modules-outside-{}.telos", std::process::id()));
        std::fs::write(&outside, "pub fn x() { 1 }\n").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("lib/escape.telos")).unwrap();
        write("escape.telos", "import lib/escape\nfn main() { escape.x() }\n");
        let out = telos(&["run", &path("escape.telos")]);
        assert_eq!(out.code, 1);
        assert!(
            out.err.contains(":1:8: error[unresolved-module]: cannot resolve module lib/escape: ")
                && out.err.contains("is outside"),
            "{}",
            out.err
        );
        // A link that stays inside the root is an ordinary module.
        std::os::unix::fs::symlink(dir.join("lib/util.telos"), dir.join("lib/alias.telos"))
            .unwrap();
        write("alias.telos", "import lib/alias\nfn main() { 2 }\n");
        let out = telos(&["check", &path("alias.telos")]);
        assert!(out.out.contains("error[type-mismatch]: f returns"), "{}", out.out);
        std::fs::remove_file(&outside).unwrap();
    }
    // Standard input resolves imports against the working directory.
    let stdin = telos_with(&["run", "-"], "import data_lib\nfn main() { data_lib.x() }\n");
    assert!(stdin.err.starts_with("<stdin>:1:8: error[unresolved-module]"), "{}", stdin.err);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn std_imports_come_from_the_binary_wherever_the_script_is() {
    // A script far from the checkout, next to a `std/` directory of its own: the
    // standard library is the one compiled in, and std/ files on disk are not read.
    let dir = std::env::temp_dir().join(format!("telos-cli-std-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("std")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("std/option.telos", "pub fn unwrap_or(o: Int, d: Int) -> Int { 99 }\n");
    write("std/extra.telos", "pub fn x() { 1 }\n");
    write(
        "main.telos",
        "import std/option\nimport std/int.{pow, NegativeExponent}\n\nfn main() {\n    let e = match pow(2, -1) {\n        Ok(value) => value\n        Err(NegativeExponent(n)) => n\n    }\n    (option.unwrap_or(None, 7), e, pow(2, -2))\n}\n",
    );
    write("extra.telos", "import std/extra\nfn main() { extra.x() }\n");
    let path = |name: &str| dir.join(name).display().to_string();
    expect(&telos(&["run", &path("main.telos")]), 0, "(7, -1, Err(NegativeExponent(-2)))\n", "");
    let out = telos(&["check", &path("extra.telos")]);
    assert_eq!(out.code, 1);
    assert!(
        out.out.contains(
            ":1:8: error[unresolved-module]: cannot resolve module std/extra: std/extra is not a standard module"
        ),
        "{}",
        out.out
    );
    // Standard input too.
    let stdin =
        telos_with(&["run", "-"], "import std/iterate\nfn main() { iterate.sum([1, 2, 3]) }\n");
    expect(&stdin, 0, "6\n", "");
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---- inspect: host contracts ----

/// `inspect` of each `<fixture>/main.telos` against its recorded `contract.json`
/// (`TELOS_BLESS=1` re-records them). test/wasm-contract.test.ts checks that the Wasm
/// module gives the same bytes. `inventory`: generic and included effects, an
/// imported opaque type, errors and aliases; `same-name`: the entry module and an
/// import both declare `Log`.
#[test]
fn inspect_prints_the_recorded_contract() {
    for fixture in ["inventory", "same-name"] {
        let golden = fixtures().join(fixture).join("contract.json");
        let main = format!("{fixture}/main.telos");
        let output = telos(&["inspect", &main]);
        assert_eq!((output.code, output.err.as_str()), (0, ""), "{}", output.err);
        if std::env::var_os("TELOS_BLESS").is_some() {
            std::fs::write(&golden, &output.out).unwrap();
            continue;
        }
        let recorded = std::fs::read_to_string(&golden).unwrap_or_default();
        assert!(
            recorded == output.out,
            "{fixture}/contract.json is stale; re-record with \
             TELOS_BLESS=1 cargo test -p telos-cli --test cli inspect\n{}",
            output.out
        );
        // The same program prints the same bytes.
        assert_eq!(telos(&["inspect", &main]).out, output.out);
    }
}

#[test]
fn inspect_selects_entries() {
    let output = telos(&["inspect", "--entry", "account", "inventory/main.telos"]);
    assert_eq!(output.code, 0, "{}", output.err);
    assert!(output.out.contains("\"name\": \"account\""), "{}", output.out);
    assert!(!output.out.contains("\"name\": \"restock\""), "{}", output.out);
    // Only what the entry reaches: the opaque type, without its constructors.
    assert!(output.out.contains("\"Account@ledger\""), "{}", output.out);
    assert!(output.out.contains("\"alternatives\": null"), "{}", output.out);
    assert!(output.out.contains("\"effects\": {}"), "{}", output.out);
    assert!(!output.out.contains("\"Missing\""), "{}", output.out);
}

#[test]
fn inspect_refuses_unknown_entries_and_unverified_programs() {
    expect(
        &telos(&["inspect", "--entry", "nope", "effects.telos"]),
        64,
        "",
        "effects.telos: error[host-call]: no function nope in the entry module\n",
    );
    // An imported function is not an entry of the contract.
    assert_eq!(telos(&["inspect", "--entry", "open", "inventory/main.telos"]).code, 64);
    expect(
        &telos(&["inspect", "rejected.telos"]),
        1,
        "",
        "rejected.telos:1:20: error[unknown-name]: Unknown name missing\nrejected.telos: rejected\n",
    );
    let incomplete = telos(&["inspect", "incomplete.telos"]);
    assert_eq!((incomplete.code, incomplete.out.as_str()), (2, ""));
    assert!(incomplete.err.ends_with("incomplete.telos: incomplete\n"), "{}", incomplete.err);
    let bare = telos(&["inspect"]);
    assert_eq!(bare.code, 64);
    assert!(bare.err.starts_with("telos: inspect needs a FILE\n"), "{}", bare.err);
}

/// `inspect` of `examples/checkers` against the contract `telos-bindgen`'s tests read
/// (`TELOS_BLESS=1` re-records it).
#[test]
fn inspect_records_the_checkers_contract() {
    let golden = fixtures().join("checkers.contract.json");
    let output = telos(&["inspect", "../../../../examples/checkers/checkers.telos"]);
    assert_eq!((output.code, output.err.as_str()), (0, ""), "{}", output.err);
    if std::env::var_os("TELOS_BLESS").is_some() {
        std::fs::write(&golden, &output.out).unwrap();
        return;
    }
    let recorded = std::fs::read_to_string(&golden).unwrap_or_default();
    assert!(
        recorded == output.out,
        "checkers.contract.json is stale; re-record with \
         TELOS_BLESS=1 cargo test -p telos-cli --test cli inspect"
    );
}

// ---- bind: generated host bindings ----

/// A fresh, empty directory for one test's output.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("telos-cli-bind-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn bind(out: &std::path::Path, extra: &[&str]) -> Output {
    let out = out.to_str().unwrap();
    let mut args = vec!["bind", "--target", "outline", "--out", out];
    args.extend_from_slice(extra);
    telos(&args)
}

#[test]
fn bind_writes_skips_and_checks() {
    let dir = scratch("writes");
    let out = dir.join("gen");
    let first = bind(&out, &["inventory/main.telos"]);
    let shown = |f: &str| out.join(f).display().to_string();
    expect(
        &first,
        0,
        &format!("created {}\ncreated {}\n", shown("outline.md"), shown("telos-bind.json")),
        "inventory/main.telos: note: skipping entry twice: parameter f: a function has no host value\n",
    );
    let outline = std::fs::read_to_string(out.join("outline.md")).unwrap();
    assert!(
        outline.contains("Module main; entries: account, charge, lines, peek, restock."),
        "{outline}"
    );
    let manifest = std::fs::read_to_string(out.join("telos-bind.json")).unwrap();
    assert!(manifest.contains("\"target\": \"outline\""), "{manifest}");
    // Again: nothing to do, and --check agrees.
    let again = bind(&out, &["inventory/main.telos"]);
    assert_eq!((again.code, again.out.as_str()), (0, "2 file(s) unchanged\n"), "{}", again.err);
    assert_eq!(bind(&out, &["--check", "inventory/main.telos"]).code, 0);
    // Fewer entries: the outline is out of date.
    let check = bind(&out, &["--check", "--entry", "account", "inventory/main.telos"]);
    assert_eq!(check.code, 1, "{}", check.err);
    assert!(check.out.is_empty());
    assert!(
        check.err.contains(&format!("{}: out of date\n", shown("outline.md"))),
        "{}",
        check.err
    );
    assert!(
        check.err.ends_with("stale bindings; run telos bind --target outline again\n"),
        "{}",
        check.err
    );
    assert_eq!(
        std::fs::read_to_string(out.join("outline.md")).unwrap(),
        outline,
        "--check writes nothing"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bind_refuses_edited_and_foreign_files_without_force() {
    let dir = scratch("conflicts");
    let out = dir.join("gen");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("outline.md"), "mine\n").unwrap();
    let shown = out.join("outline.md").display().to_string();
    expect(
        &bind(&out, &["--entry", "restock", "inventory/main.telos"]),
        73,
        "",
        &format!(
            "{shown}: exists and was not written by telos bind\ntelos: nothing written; --force replaces these files\n"
        ),
    );
    assert!(!out.join("telos-bind.json").exists());
    let forced = bind(&out, &["--force", "--entry", "restock", "inventory/main.telos"]);
    assert_eq!(forced.code, 0, "{}", forced.err);
    assert!(forced.out.starts_with(&format!("replaced {shown}\n")), "{}", forced.out);
    // An edit to a generated file is caught the same way.
    std::fs::write(out.join("outline.md"), "edited\n").unwrap();
    let edited = bind(&out, &["--entry", "restock", "inventory/main.telos"]);
    assert_eq!(edited.code, 73, "{}", edited.err);
    assert!(
        edited.err.starts_with(&format!("{shown}: was edited since telos bind wrote it\n")),
        "{}",
        edited.err
    );
    assert_eq!(bind(&out, &["--check", "--entry", "restock", "inventory/main.telos"]).code, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bind_reports_targets_entries_and_options() {
    let out = scratch("usage").join("gen");
    let listed = telos(&["bind", "--list-targets"]);
    assert_eq!(listed.code, 0);
    assert!(listed.out.starts_with("effect-ts "), "{}", listed.out);
    assert!(listed.out.contains("\noutline "), "{}", listed.out);
    assert!(listed.out.contains("\nrust         Rust host bindings"), "{}", listed.out);
    assert!(listed.out.contains("\ntypescript "), "{}", listed.out);
    assert!(!listed.out.contains("planned"), "{}", listed.out);
    let o = out.to_str().unwrap();
    expect(
        &telos(&["bind", "--target", "cobol", "--out", o, "effects.telos"]),
        64,
        "",
        "telos: unknown target `cobol` (available: effect-ts, outline, rust, typescript)\n",
    );
    expect(
        &bind(&out, &["--option", "x=1", "inventory/main.telos"]),
        64,
        "",
        "inventory/main.telos: note: skipping entry twice: parameter f: a function has no host value\n\
         inventory/main.telos: error[bind]: outline: option x: the outline target takes no options\n",
    );
    expect(
        &bind(&out, &["--entry", "twice", "inventory/main.telos"]),
        69,
        "",
        "inventory/main.telos: error[bind]: entry twice has no host binding: parameter f: a function has no host value\n",
    );
    expect(
        &bind(&out, &["--entry", "nope", "effects.telos"]),
        64,
        "",
        "effects.telos: error[host-call]: no function nope in the entry module\n",
    );
    assert_eq!(bind(&out, &["rejected.telos"]).code, 1);
    assert_eq!(bind(&out, &["incomplete.telos"]).code, 2);
    assert!(!out.exists(), "a refused bind creates nothing");
}

#[test]
fn bind_covers_the_checkers_example() {
    let dir = scratch("checkers");
    let out = dir.join("gen");
    let run = bind(&out, &["--entry", "play", "../../../../examples/checkers/checkers.telos"]);
    assert_eq!((run.code, run.err.as_str()), (0, ""), "{}", run.err);
    let outline = std::fs::read_to_string(out.join("outline.md")).unwrap();
    assert!(outline.contains("### `Terminal` (module `checkers`, host `Terminal`)"), "{outline}");
    assert!(outline.contains("- starts: an execution granting `Terminal`"), "{outline}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bind_rust_writes_the_bindings_its_crate_compiles_and_runs() {
    // `crates/telos-bindgen-rust/tests/run.rs` compiles and runs these recorded files.
    let recorded = fixtures().join("../../../telos-bindgen-rust/tests/fixtures");
    for (name, path) in [
        ("inventory", "inventory/main.telos"),
        ("checkers", "../../../../examples/checkers/checkers.telos"),
    ] {
        let dir = scratch(&format!("rust-{name}"));
        let out = dir.join("gen");
        let o = out.to_str().unwrap();
        let run = telos(&["bind", "--target", "rust", "--out", o, path]);
        assert_eq!(run.code, 0, "{}", run.err);
        let written = std::fs::read_to_string(out.join("bindings.rs")).unwrap();
        let golden = std::fs::read_to_string(recorded.join(format!("{name}.rs"))).unwrap();
        assert!(
            written == golden,
            "{name}: telos bind --target rust differs from the recorded file"
        );
        let o2 = out.to_str().unwrap();
        let named =
            telos(&["bind", "--target", "rust", "--option", "module=host", "--out", o2, path]);
        assert_eq!(named.code, 0, "{}", named.err);
        assert!(out.join("host.rs").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn bind_typescript_targets_write_bindings_and_refuse_what_they_cannot_bind() {
    let dir = scratch("typescript");
    for target in ["typescript", "effect-ts"] {
        let out = dir.join(target);
        let o = out.to_str().unwrap();
        let run = telos(&[
            "bind",
            "--target",
            target,
            "--out",
            o,
            "--option",
            "package=@acme/telos",
            "same-name/main.telos",
        ]);
        assert_eq!(run.code, 0, "{}", run.err);
        let index = std::fs::read_to_string(out.join("index.ts")).unwrap();
        let import =
            if target == "typescript" { "@acme/telos/bind\"" } else { "@acme/telos/bind/effect\"" };
        assert!(index.contains(import), "{index}");
        // The imported `Log` is keyed `Log@audit` and named `AuditLog` on the host.
        assert!(index.contains("\"Log@audit\": AuditLog$d"), "{index}");
        assert!(index.contains("const $contract: unknown = JSON.parse("), "{index}");
        let bad = dir.join(format!("{target}-bad"));
        expect(
            &telos(&[
                "bind",
                "--target",
                target,
                "--out",
                bad.to_str().unwrap(),
                "--option",
                "package=a\"b",
                "same-name/main.telos",
            ]),
            64,
            "",
            &format!(
                "same-name/main.telos: error[bind]: {target}: option package: `a\"b` is not a module specifier\n"
            ),
        );
        assert!(!bad.exists());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bind_escapes_a_module_id_that_could_end_a_comment() {
    // The module id is the file's stem, which may hold any character; in generated
    // code it appears in comments and string literals, and must not end either.
    let dir = scratch("escape");
    let name = "new\nline\u{2028}*";
    std::fs::write(dir.join(format!("{name}.telos")), "fn add(a: Int, b: Int) -> Int { a + b }\n")
        .unwrap();
    for (target, file) in
        [("rust", "bindings.rs"), ("typescript", "index.ts"), ("effect-ts", "index.ts")]
    {
        let out = dir.join(target);
        let run = telos_in(
            &dir,
            &["bind", "--target", target, "--out", out.to_str().unwrap(), &format!("{name}.telos")],
            "",
        );
        assert_eq!(run.code, 0, "{}", run.err);
        let text = std::fs::read_to_string(out.join(file)).unwrap();
        for line in text.lines() {
            assert!(!line.starts_with("line"), "{target}: a comment was ended:\n{text}");
        }
        assert!(!text.contains('\u{2028}'), "{target}: a raw line separator:\n{text}");
        assert!(text.contains("new\\u{000A}line"), "{target}: the escaped id is shown:\n{text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- fmt: the formatter runs as ordinary Telos code ----

#[test]
fn fmt_stdin_and_check() {
    let input = "fn main(){1+2}";
    let expected = "fn main() {\n    1 + 2\n}\n";
    expect(&telos_with(&["fmt", "-"], input), 0, expected, "");
    expect(&telos_with(&["fmt", "--check", "-"], input), 1, "", "<stdin>: needs formatting\n");
    expect(&telos_with(&["fmt", "--check", "-"], expected), 0, "", "");
    let bad = telos_with(&["fmt", "-"], "fn main(){");
    assert_eq!(bad.code, 1);
    assert!(bad.err.contains("error[syntax]"));
    assert!(bad.out.is_empty());
    assert_eq!(telos_with(&["fmt", "--write", "-"], input).code, 64);
    assert_eq!(telos(&["fmt", "--check", "--write", "pure.telos"]).code, 64);
    assert_eq!(telos(&["fmt", "pure.telos", "effects.telos"]).code, 64);
}

#[test]
fn fmt_write_validates_every_file_before_touching_any() {
    let dir = scratch("fmt");
    std::fs::write(dir.join("a.telos"), "fn a(){ 1}").unwrap();
    std::fs::write(dir.join("b.telos"), "fn b(){").unwrap();
    let rejected = telos_in(&dir, &["fmt", "--write", "a.telos", "b.telos"], "");
    assert_eq!(rejected.code, 1);
    assert_eq!(std::fs::read_to_string(dir.join("a.telos")).unwrap(), "fn a(){ 1}");
    assert_eq!(std::fs::read_to_string(dir.join("b.telos")).unwrap(), "fn b(){");

    std::fs::write(dir.join("b.telos"), "import unknown/module\nfn b(){a()}").unwrap();
    expect(&telos_in(&dir, &["fmt", "--write", "a.telos", "b.telos"], ""), 0, "", "");
    assert_eq!(std::fs::read_to_string(dir.join("a.telos")).unwrap(), "fn a() {\n    1\n}\n");
    assert_eq!(
        std::fs::read_to_string(dir.join("b.telos")).unwrap(),
        "import unknown/module\nfn b() {\n    a()\n}\n"
    );
    expect(&telos_in(&dir, &["fmt", "--check", "a.telos", "b.telos"], ""), 0, "", "");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---- compile: checked artifacts (docs/artifacts.md) ----

/// Compile `fixtures/<name>.telos` into `dir/<name>.telosc`.
fn compiled(dir: &std::path::Path, name: &str) -> PathBuf {
    let out = dir.join(format!("{name}.telosc"));
    let source = fixtures().join(format!("{name}.telos"));
    let compiled = telos(&["compile", "--out", out.to_str().unwrap(), source.to_str().unwrap()]);
    expect(&compiled, 0, "", "");
    out
}

#[test]
fn a_compiled_artifact_runs_as_its_source() {
    let dir = scratch("artifacts");
    // (fixture, run arguments after FILE, flags before it, standard input)
    let runs: &[(&str, &[&str], &[&str], &str)] = &[
        ("pure", &[], &[], ""),
        ("pure", &["123456789012345678901234567890", "-1"], &["--entry", "add"], ""),
        ("pure", &["\"b\""], &["--entry", "find"], ""),
        ("pure", &["1"], &["--entry", "add"], ""),
        ("pure", &["1", "\"x\""], &["--entry", "add"], ""),
        ("pure", &[], &["--entry", "nope"], ""),
        ("effects", &[], &["--grant", "Ask", "--entry", "ask"], "41\n"),
        ("effects", &[], &["--entry", "ask"], ""),
        ("host", &["2"], &["--grant=Console"], "40\n\"x\"\nnope\n2\n()\n"),
        ("host", &["2"], &["--grant=Console"], "40\n"),
        ("host", &["1"], &["--grant", "Nope"], ""),
        ("loops", &["[1.5, 2.5, -1.0]"], &["--entry", "mean"], ""),
        ("loops", &["[1, 2.0]"], &["--entry", "halves"], ""),
        (
            "loops",
            &["[1, 2, 3, 4]"],
            &["--grant", "Console", "--entry", "approved"],
            "true\ntrue\nfalse\n",
        ),
        ("requires", &["\"ok\""], &["--grant", "Approval", "--entry", "review"], "true\n"),
    ];
    for (name, args, flags, stdin) in runs {
        let artifact = compiled(&dir, name);
        let artifact = artifact.to_str().unwrap();
        let source = format!("{name}.telos");
        let run = |file: &str| {
            let mut argv = vec!["run"];
            argv.extend_from_slice(flags);
            argv.push(file);
            argv.extend_from_slice(args);
            telos_with(&argv, stdin)
        };
        let (from_source, from_artifact) = (run(&source), run(artifact));
        assert_eq!(
            (
                from_artifact.code,
                from_artifact.out.as_str(),
                from_artifact.err.replace(artifact, &source)
            ),
            (from_source.code, from_source.out.as_str(), from_source.err.clone()),
            "{name} {flags:?} {args:?}"
        );
    }
    // Without a source, a runtime diagnostic has no line and column.
    let artifact = compiled(&dir, "pure");
    let deep = telos(&["run", "--entry", "deep", artifact.to_str().unwrap(), "0"]);
    assert_eq!(deep.code, 4, "{}", deep.err);
    assert!(
        deep.err.starts_with(&format!("{}: error[frame-limit]: ", artifact.display())),
        "{}",
        deep.err
    );
}

#[test]
fn a_module_graph_compiles_to_one_artifact() {
    let dir = scratch("artifact-modules");
    let out = dir.join("counter.telosc");
    let path = examples("counter/main.telos");
    expect(&telos(&["compile", "-o", out.to_str().unwrap(), &path]), 0, "", "");
    // The artifact holds every module: it runs from anywhere.
    expect(&telos_in(&dir, &["run", "counter.telosc"], ""), 0, "(10, 11)\n", "");
    let modules = fixtures().join("modules");
    // `-o -` writes the same bytes to standard output.
    let stdout = Command::new(env!("CARGO_BIN_EXE_telos"))
        .args(["compile", "-o", "-", "main.telos"])
        .current_dir(&modules)
        .output()
        .unwrap();
    assert!(stdout.status.success() && stdout.stdout.starts_with(b"\x89TELOS\r\n"));
    let linked = telos_in(&modules, &["compile", "-o", out.to_str().unwrap(), "main.telos"], "");
    expect(&linked, 0, "", "");
    assert_eq!(std::fs::read(&out).unwrap(), stdout.stdout);
    expect(
        &telos_in(&dir, &["run", "--grant", "io.Ask", "counter.telosc"], "41\n"),
        0,
        "? io.Ask.Question()\n42\n",
        "",
    );
}

#[test]
fn compile_writes_next_to_the_script_and_refuses_what_would_not_run() {
    let dir = scratch("artifact-default");
    std::fs::copy(fixtures().join("pure.telos"), dir.join("pure.telos")).unwrap();
    expect(&telos_in(&dir, &["compile", "pure.telos"], ""), 0, "", "");
    let bytes = std::fs::read(dir.join("pure.telosc")).unwrap();
    assert!(bytes.starts_with(b"\x89TELOS\r\n\x03\x00\x00\x00"), "{:?}", &bytes[..12]);
    // Compiling is deterministic.
    expect(&telos_in(&dir, &["compile", "-o", "again.telosc", "pure.telos"], ""), 0, "", "");
    assert_eq!(std::fs::read(dir.join("again.telosc")).unwrap(), bytes);
    // Only a program that would run compiles; nothing is written otherwise.
    let rejected = dir.join("rejected.telosc");
    expect(
        &telos(&["compile", "-o", rejected.to_str().unwrap(), "rejected.telos"]),
        1,
        "",
        "rejected.telos:1:20: error[unknown-name]: Unknown name missing\nrejected.telos: rejected\n",
    );
    let incomplete = telos(&["compile", "-o", rejected.to_str().unwrap(), "incomplete.telos"]);
    assert_eq!((incomplete.code, incomplete.out.as_str()), (2, ""));
    assert!(incomplete.err.ends_with("incomplete.telos: incomplete\n"), "{}", incomplete.err);
    assert!(!rejected.exists());
    let stdin = telos_with(&["compile", "-"], "fn main() -> Int { 1 }\n");
    assert_eq!(stdin.code, 64);
    assert!(stdin.err.starts_with("telos: compile reads standard input only with --out"));
}

#[test]
fn damaged_and_foreign_artifacts_are_refused() {
    let dir = scratch("artifact-damaged");
    let artifact = compiled(&dir, "pure");
    let bytes = std::fs::read(&artifact).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let mut version = bytes.clone();
    version[8] = 1;
    let mut flipped = bytes.clone();
    *flipped.last_mut().unwrap() ^= 0xff;
    for (path, reason) in [
        (write("truncated.telosc", &bytes[..40]), "the artifact is truncated"),
        (
            write("version.telosc", &version),
            "artifact format version 1 is not supported (this runtime reads version 3); \
             recompile it from source",
        ),
        (
            write("damaged.telosc", &flipped),
            "the artifact's checksum does not match: it is damaged",
        ),
    ] {
        expect(&telos(&["run", &path]), 1, "", &format!("{path}: error[artifact]: {reason}\n"));
    }
}
