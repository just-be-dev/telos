//! Module graphs end to end: host requests, linking, checking and running.

use telos_core::Source;
use telos_modules::{
    AnswerError, Limits, MemoryHost, ModuleGraph, ModuleId, Request, load_graph, load_graph_with,
};

const COUNTERS: &str = "pub effect Counter =
    | Next -> Int

pub fn pair() {
    (Counter.Next, Counter.Next)
}
";

const LOCAL: &str = "import counters.{Counter}

pub impl counting_from(start: Int) for Counter {
    mut current = start

    Next => {
        let value = current
        current += 1
        value
    }
}
";

const MAIN: &str = "import counters
import counters/local as local_counter

fn main() {
    counters.pair() given local_counter.counting_from(10)
}
";

fn spec_host() -> MemoryHost {
    MemoryHost::new().with("counters", COUNTERS).with("counters/local", LOCAL).with("main", MAIN)
}

/// Link, check and call `main`; the rendered result or the rendered diagnostics.
fn run(mut host: MemoryHost) -> Result<String, Vec<String>> {
    let mut linked = match load_graph(&mut host, "main") {
        Ok(linked) => linked,
        Err(rejected) => {
            return Err(rejected.diagnostics.iter().map(|d| rejected.sources.render(d)).collect());
        }
    };
    let entry = linked.sources.iter().next().expect("the entry").1.clone();
    let parsed =
        std::mem::replace(&mut linked.program, telos_syntax::ast::Program { decls: Vec::new() });
    let program = match telos::Program::from_parsed(&entry, parsed) {
        Ok(program) => program,
        Err(e) => {
            let d = e.diagnostic().expect("a diagnostic");
            return Err(vec![linked.render(d)]);
        }
    };
    program.call("main", &[]).map(|v| v.to_string()).map_err(|e| vec![format!("{e:?}")])
}

fn rejects(host: MemoryHost, needle: &str) -> Vec<String> {
    let errors = run(host).expect_err("rejected");
    assert!(errors.iter().any(|e| e.contains(needle)), "{needle:?} not in {errors:#?}");
    errors
}

#[test]
fn the_spec_counter_example_runs_twice() {
    assert_eq!(run(spec_host()).as_deref(), Ok("(10, 11)"));
    assert_eq!(run(spec_host()).as_deref(), Ok("(10, 11)"));
}

#[test]
fn three_ways_to_import_one_installer() {
    for main in [
        "import counters\nimport counters/local\nfn main() { counters.pair() given local.counting_from(1) }",
        "import counters\nimport counters/local as provider\nfn main() { counters.pair() given provider.counting_from(1) }",
        "import counters.{pair}\nimport counters/local.{counting_from}\nfn main() { pair() given counting_from(1) }",
    ] {
        assert_eq!(run(spec_host().with("main", main)).as_deref(), Ok("(1, 2)"), "{main}");
    }
}

#[test]
fn a_reexport_keeps_the_effects_identity() {
    // `facade` re-exports `Counter` and the installer; the entry handles requests made
    // through both paths with one installation.
    let host = spec_host()
        .with("facade", "pub import counters.{Counter}\npub import counters/local.{counting_from}\n")
        .with(
            "main",
            "import counters\nimport facade as f\n\nfn both() -> (Int, Int) requires f.Counter {\n    (f.Counter.Next, counters.Counter.Next)\n}\n\nfn main() { both() given f.counting_from(5) }\n",
        );
    assert_eq!(run(host).as_deref(), Ok("(5, 6)"));
}

#[test]
fn a_public_qualified_import_exports_its_qualifier() {
    let host = spec_host().with("all", "pub import counters\npub import counters/local\n").with(
        "main",
        "import all\nfn main() { all.counters.pair() given all.local.counting_from(3) }",
    );
    assert_eq!(run(host).as_deref(), Ok("(3, 4)"));
}

#[test]
fn private_members_and_unknown_members_are_rejected() {
    let lib = "fn hidden() { 1 }\npub fn shown() { hidden() }\n";
    let errors = rejects(
        MemoryHost::new().with("lib", lib).with("main", "import lib.{hidden}\nfn main() { 1 }"),
        "private-member",
    );
    assert_eq!(errors, ["main.telos:1:13: error[private-member]: hidden is private to module lib"]);
    rejects(
        MemoryHost::new().with("lib", lib).with("main", "import lib\nfn main() { lib.hidden() }"),
        "hidden is private to module lib",
    );
    rejects(
        MemoryHost::new().with("lib", lib).with("main", "import lib\nfn main() { lib.nope() }"),
        "module lib has no member nope",
    );
    // A private helper stays callable through the public function.
    let host =
        MemoryHost::new().with("lib", lib).with("main", "import lib\nfn main() { lib.shown() }");
    assert_eq!(run(host).as_deref(), Ok("1"));
}

#[test]
fn names_the_module_does_not_import_are_not_in_scope() {
    // `lib` cannot see the entry's private `helper`, nor `main` lib's `f` unimported.
    let host = MemoryHost::new()
        .with("lib", "pub fn f() { helper() }\n")
        .with("main", "import lib\nfn helper() { 1 }\nfn main() { lib.f() }");
    let errors = rejects(host, "unknown-name");
    assert!(errors[0].starts_with("lib.telos:1:14:"), "{errors:?}");
    let host = MemoryHost::new()
        .with("lib", "pub fn f() { 1 }\n")
        .with("main", "import lib\nfn main() { f() }");
    rejects(host, "unknown-name");
}

#[test]
fn colliding_bindings_cycles_and_wildcards_are_rejected() {
    let host = MemoryHost::new()
        .with("a", "pub fn f() { 1 }\n")
        .with("b", "pub fn f() { 2 }\n")
        .with("main", "import a.{f}\nimport b.{f}\nfn main() { f() }");
    rejects(host, "duplicate-binding");
    let host = MemoryHost::new()
        .with("a", "pub fn f() { 1 }\n")
        .with("main", "import a.{f}\nfn f() { 2 }\nfn main() { f() }");
    rejects(host, "f is bound twice");
    let host = MemoryHost::new()
        .with("a", "import b\npub fn f() { 1 }\n")
        .with("b", "import a\npub fn g() { 1 }\n")
        .with("main", "import a\nfn main() { a.f() }");
    let errors = rejects(host, "import-cycle");
    assert_eq!(errors, ["b.telos:1:8: error[import-cycle]: import cycle: a -> b -> a"]);
    let host = MemoryHost::new().with("main", "import main\nfn main() { 1 }");
    rejects(host, "import cycle: main -> main");
    let host = MemoryHost::new()
        .with("a", "pub fn f() { 1 }\n")
        .with("main", "import a.*\nfn main() { 1 }");
    rejects(host, "Wildcard imports are not supported");
}

#[test]
fn opaque_types_are_constructed_and_matched_only_at_home() {
    let users = "pub opaque type UserId = | UserId(String)

pub fn make(name: String) -> UserId { UserId(name) }

pub fn show(id: UserId) -> String {
    match id {
        UserId(name) => name
    }
}
";
    let ok = "import users\nfn main() { users.show(users.make(\"ada\")) }";
    let host = MemoryHost::new().with("users", users).with("main", ok);
    assert_eq!(run(host).as_deref(), Ok("\"ada\""));
    for main in [
        "import users.{UserId}\nfn main() { UserId(\"x\") }",
        "import users\nfn main() { users.UserId.UserId(\"x\") }",
        "import users.{UserId, make}\nfn main() {\n    match make(\"x\") {\n        UserId.UserId(n) => n\n    }\n}",
    ] {
        rejects(MemoryHost::new().with("users", users).with("main", main), "opaque-type");
    }
    // The constructor is not a member, so naming it is a missing member.
    rejects(
        MemoryHost::new().with("users", users).with("main", "import users\nfn main() { users.make(\"x\") }\nfn f(u: users.UserId) -> String {\n    match u {\n        users.UserId(n) => n\n    }\n}"),
        "UserId",
    );
}

#[test]
fn transparent_unions_export_their_constructors() {
    let shapes = "pub type Shape =\n    | Circle(Int)\n    | Square(Int)\n\npub fn area(s: Shape) -> Int {\n    match s {\n        Circle(r) => 3 * r * r\n        Square(a) => a * a\n    }\n}\n";
    for main in [
        "import shapes\nfn main() { shapes.area(shapes.Circle(2)) }",
        "import shapes.{area, Shape}\nfn main() { area(Shape.Circle(2)) }",
        "import shapes.{area, Circle as Round}\nfn main() { area(Round(2)) }",
        "import shapes\nfn f(s: shapes.Shape) -> Int {\n    match s {\n        shapes.Circle(r) => r\n        shapes.Square(a) => a\n    }\n}\nfn main() { f(shapes.Circle(12)) }",
    ] {
        let host = MemoryHost::new().with("shapes", shapes).with("main", main);
        assert_eq!(run(host).as_deref(), Ok("12"), "{main}");
    }
    // Importing the type does not bind its constructors.
    let host = MemoryHost::new()
        .with("shapes", shapes)
        .with("main", "import shapes.{Shape}\nfn main() { Circle(1) }");
    rejects(host, "Circle is not declared or imported in module main");
}

#[test]
fn same_spelling_in_two_modules_stays_distinct() {
    // Two `Counter` effects: handling one does not handle the other.
    let host = MemoryHost::new()
        .with("a", "pub effect Counter =\n    | Next -> Int\n\npub impl one() for Counter {\n    Next => 1\n}\n")
        .with("b", "pub effect Counter =\n    | Next -> Int\n\npub fn next() -> Int requires Counter { Counter.Next }\n")
        .with("main", "import a\nimport b\nfn main() { b.next() given a.one() }");
    run(host).expect_err("a.Counter does not answer b.Counter");
}

#[test]
fn std_module_declares_dynamic_loading() {
    let main = "import std/module.{Module, LoadError}

type Plugin = { name: String }

impl fixture() for Module<Plugin> {
    Load(\"echo\") => { name: \"echo\" }
    Load(path) => LoadError(path, \"missing\")
}

fn load(path: String) -> Result<Plugin, LoadError> requires Module<Plugin> {
    Module.Load(path)
}

fn name(r: Result<Plugin, LoadError>) -> String {
    match r {
        Ok(p) => p.name
        Err(LoadError(_, reason)) => reason
    }
}

fn main() {
    (name(load(\"echo\") given fixture()), name(load(\"absent\") given fixture()))
}
";
    assert_eq!(run(MemoryHost::new().with("main", main)).as_deref(), Ok("(\"echo\", \"missing\")"));
    rejects(
        MemoryHost::new().with("main", "import std/nothing\nfn main() { 1 }"),
        "cannot resolve module std/nothing: std/nothing is not a standard module",
    );
}

/// A host that records every request it is asked and knows only `main`.
struct Recording {
    main: &'static str,
    asked: Vec<String>,
}

impl telos_modules::ModuleHost for Recording {
    fn resolve(
        &mut self,
        importer: Option<&ModuleId>,
        specifier: &str,
    ) -> Result<ModuleId, String> {
        self.asked.push(format!("resolve {specifier}"));
        if importer.is_none() { Ok(ModuleId::new(specifier)) } else { Err("not here".into()) }
    }

    fn load(&mut self, module: &ModuleId) -> Result<telos_modules::Loaded, String> {
        self.asked.push(format!("load {module}"));
        Ok(telos_modules::Loaded { origin: "main.telos".into(), text: self.main.into() })
    }
}

#[test]
fn the_standard_library_is_bundled_and_never_asked_of_the_host() {
    // Same-named functions from several modules (`option.map`, `result.map`,
    // `iterate.first`, `pair.first`), a selective import of an associated error type,
    // and a program declaration that shares a std name.
    let main = "import std/option
import std/result
import std/iterate
import std/pair
import std/int.{pow, NegativeExponent}

fn first() -> Int { 0 }

fn root(n: Int) -> Result<Int, NegativeExponent> { pow(n, 2) }

fn main() {
    let caught = match pow(2, -1) {
        Ok(value) => value
        Err(NegativeExponent(e)) => e
    }
    (
        option.map(iterate.first([3, 4]), fn(x: Int) { x + 1 }),
        result.map(root(3), fn(x: Int) { x * 2 }),
        pair.first((first(), 1)),
        caught,
        pow(2, -3)
    )
}
";
    let mut host = Recording { main, asked: Vec::new() };
    let linked = load_graph(&mut host, "main").expect("links");
    assert_eq!(host.asked, ["resolve main", "load main"]);
    let ids: Vec<&str> = linked.modules.iter().map(ModuleId::as_str).collect();
    assert!(ids.contains(&"std/int") && ids.contains(&"std/iterate"), "{ids:?}");
    let origins: Vec<&str> = linked.sources.iter().map(|(_, s)| s.name()).collect();
    assert!(origins.contains(&"std/int.telos"), "{origins:?}");
    assert_eq!(
        run(MemoryHost::new().with("main", main)).as_deref(),
        Ok("(Some(4), Ok(18), 0, -1, Err(NegativeExponent(-3)))")
    );
    assert_eq!(telos_modules::STD_VERSION, "0.4.0");
    assert!(telos_modules::std_module("std/option").is_some_and(|m| !m.language));
}

#[test]
fn std_paths_are_reserved() {
    // The host cannot shadow a standard module, nor add one under std/.
    let host = MemoryHost::new()
        .with("std/option", "pub fn unwrap_or(o: Int, d: Int) -> Int { 99 }")
        .with("main", "import std/option\nfn main() { option.unwrap_or(None, 7) }");
    assert_eq!(run(host).as_deref(), Ok("7"));
    rejects(
        MemoryHost::new()
            .with("std/extra", "pub fn x() { 1 }")
            .with("main", "import std/extra\nfn main() { extra.x() }"),
        "std/extra is not a standard module (std/ is reserved for the standard library 0.4.0",
    );
    // A host that resolves a specifier of its own to a std/ id gets the bundled
    // module, or a refusal for an id the library does not have.
    struct Alias;
    impl telos_modules::ModuleHost for Alias {
        fn resolve(&mut self, _: Option<&ModuleId>, specifier: &str) -> Result<ModuleId, String> {
            Ok(ModuleId::new(match specifier {
                "opt" => "std/option",
                "bad" => "std/bad",
                other => other,
            }))
        }
        fn load(&mut self, module: &ModuleId) -> Result<telos_modules::Loaded, String> {
            assert_eq!(module.as_str(), "main", "only main is loaded by the host");
            let text = "import opt\nimport bad\nfn main() { opt.unwrap_or(None, 1) }";
            Ok(telos_modules::Loaded { origin: "main".into(), text: text.into() })
        }
    }
    let rejected = load_graph(&mut Alias, "main").expect_err("std/bad is not a module");
    let errors: Vec<String> =
        rejected.diagnostics.iter().map(|d| rejected.sources.render(d)).collect();
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert!(
        errors[0].contains("[unresolved-module]") && errors[0].contains("std/bad"),
        "{errors:#?}"
    );
}

#[test]
fn std_names_render_qualified_in_diagnostics() {
    // A std error type is not in scope without importing it.
    let errors = rejects(
        MemoryHost::new().with(
            "main",
            "import std/int\nfn f() -> Result<Int, NegativeExponent> { int.pow(2, 2) }\nfn main() { f() }",
        ),
        "unknown-name",
    );
    assert!(errors.iter().all(|e| !e.contains('@')), "{errors:?}");
}

#[test]
fn unresolved_and_unloadable_modules_are_reported_at_the_import() {
    let errors = rejects(
        MemoryHost::new().with("main", "fn main() { 1 }\nimport nowhere\n"),
        "unresolved-module",
    );
    assert_eq!(
        errors,
        ["main.telos:2:8: error[unresolved-module]: cannot resolve module nowhere: not found"]
    );
    let errors = rejects(MemoryHost::new(), "cannot resolve the entry module main");
    assert_eq!(errors.len(), 1);
}

#[test]
fn syntax_errors_point_into_their_own_module() {
    let host = MemoryHost::new()
        .with("lib", "pub fn f( { 1 }\n")
        .with("main", "import lib\nfn main() { 1 }");
    let errors = rejects(host, "syntax");
    assert!(errors[0].starts_with("lib.telos:1:"), "{errors:?}");
    // A checker error in a dependency, rendered in its file.
    let host = MemoryHost::new()
        .with("lib", "pub fn f() -> Int { \"no\" }\n")
        .with("main", "import lib\nfn main() { lib.f() }");
    let errors = rejects(host, "type-mismatch");
    assert_eq!(
        errors,
        ["lib.telos:1:19: error[type-mismatch]: f returns: expected Int, found String"]
    );
}

#[test]
fn a_single_module_links_to_the_same_program_as_parse() {
    let text = "fn helper() { 1 }\nfn main() { helper() + 1 }\n";
    let linked = load_graph(&mut MemoryHost::new().with("main", text), "main").expect("links");
    let source = Source::new("main.telos", text).expect("small");
    assert_eq!(linked.program, telos_syntax::parse(&source).expect("parses"));
    assert_eq!(linked.modules, [ModuleId::new("main")]);
}

#[test]
fn an_async_host_answers_in_any_order() {
    let mut graph = ModuleGraph::new("main");
    let [Request::Resolve { ticket, importer: None, .. }] = graph.pending()[..] else { panic!() };
    graph.resolved(ticket, ModuleId::new("main")).expect("answer");
    let [Request::Load { ticket, .. }] = graph.pending()[..] else { panic!() };
    // Answering a load with a resolve is refused, and so is a stale ticket.
    assert_eq!(graph.resolved(ticket, ModuleId::new("x")), Err(AnswerError::WrongKind(ticket)));
    graph.loaded(ticket, "main.telos", MAIN).expect("answer");
    assert_eq!(graph.loaded(ticket, "main.telos", MAIN), Err(AnswerError::UnknownTicket(ticket)));
    // Both imports are asked at once; answer them in reverse.
    let mut requests = graph.pending();
    assert_eq!(requests.len(), 2);
    requests.reverse();
    for r in requests {
        let Request::Resolve { ticket, importer, specifier, at } = r else { panic!() };
        assert_eq!(importer, Some(ModuleId::new("main")));
        assert!(at.is_some());
        graph.resolved(ticket, ModuleId::new(specifier)).expect("answer");
    }
    while !graph.is_complete() {
        for r in graph.pending().into_iter().rev() {
            match r {
                Request::Load { ticket, module } => {
                    let text = if module.as_str() == "counters" { COUNTERS } else { LOCAL };
                    graph.loaded(ticket, format!("{module}.telos"), text).expect("answer");
                }
                Request::Resolve { ticket, specifier, .. } => {
                    graph.resolved(ticket, ModuleId::new(specifier)).expect("answer");
                }
            }
        }
    }
    let linked = graph.link().expect("links");
    // Dependencies first; the sources are laid out entry first, in import order.
    assert_eq!(
        linked.modules,
        [ModuleId::new("counters"), ModuleId::new("counters/local"), ModuleId::new("main")]
    );
    let order: Vec<&str> = linked.sources.iter().map(|(_, s)| s.name()).collect();
    assert_eq!(order, ["main.telos", "counters.telos", "counters/local.telos"]);
    // The same program as a synchronous host builds.
    let sync = load_graph(&mut spec_host(), "main").expect("links");
    assert_eq!(sync.program, linked.program);
}

#[test]
fn shared_imports_are_loaded_once_and_the_graph_is_bounded() {
    #[derive(Default)]
    struct Counting {
        inner: MemoryHost,
        loads: Vec<String>,
    }
    impl telos_modules::ModuleHost for Counting {
        fn resolve(
            &mut self,
            importer: Option<&ModuleId>,
            specifier: &str,
        ) -> Result<ModuleId, String> {
            self.inner.resolve(importer, specifier)
        }
        fn load(&mut self, module: &ModuleId) -> Result<telos_modules::Loaded, String> {
            self.loads.push(module.to_string());
            self.inner.load(module)
        }
    }
    let mut host = Counting { inner: spec_host(), loads: Vec::new() };
    load_graph(&mut host, "main").expect("links");
    host.loads.sort();
    assert_eq!(host.loads, ["counters", "counters/local", "main"]);
    let errors =
        load_graph_with(&mut spec_host(), "main", Limits { max_modules: 2 }).expect_err("bounded");
    assert!(errors.diagnostics.iter().any(|d| d.code.as_str() == "too-many-modules"));
}

/// Two modules export functions and errors of the same names; a third uses them
/// qualified, renamed and selectively, passes them as values, and leaves effects and
/// error sets to inference across the module boundary.
const NUMBERS: &str = "// Private helper: callable inside, invisible outside.
fn clamp_low(n: Int) -> Int {
    n < 0 ? { 0 } ?? { n }
}

pub error TooBig(limit: Int)

pub fn max(a: Int, b: Int) -> Int {
    a > b ? { a } ?? { b }
}

pub fn double(n: Int) -> Int { clamp_low(n) * 2 }

// Inferred error set: `TooBig`.
pub fn bounded(n: Int, limit: Int) {
    n > limit ? { return Err(TooBig(limit)) }
    Ok(n)
}
";

const WORDS: &str = "pub error TooBig(limit: Int)

pub fn max(a: String, b: String) -> String {
    \"{a}{b}\"
}

pub effect Log =
    | Note(text: String) -> ()

// Inferred effect row: `Log`.
pub fn shout(text: String) {
    Log.Note(text)
    \"{text}!\"
}
";

fn numbers_host(main: &str) -> MemoryHost {
    MemoryHost::new().with("util/numbers", NUMBERS).with("util/words", WORDS).with("main", main)
}

#[test]
fn qualified_renamed_and_selective_imports_with_same_named_exports() {
    let main = "import util/numbers
import util/words as w
import util/numbers.{double, max as larger}
import util/words.{max as longest, Log}

fn main() {
    (numbers.max(1, 9), larger(4, 2), w.max(\"ab\", \"c\"), longest(\"x\", \"yz\"), double(-3), double(5))
}
";
    assert_eq!(run(numbers_host(main)).as_deref(), Ok("(9, 4, \"abc\", \"xyz\", 0, 10)"));
}

#[test]
fn private_helpers_stay_private() {
    let main = "import util/numbers\nfn main() { numbers.clamp_low(1) }";
    rejects(numbers_host(main), "clamp_low is private to module util/numbers");
    let main = "import util/numbers.{double, clamp_low}\nfn main() { 1 }";
    rejects(numbers_host(main), "clamp_low is private to module util/numbers");
    // The entry's own `clamp_low` is a different function.
    let main = "import util/numbers\nfn clamp_low(n: Int) -> Int { n }\nfn main() { (clamp_low(-1), numbers.double(-1)) }";
    assert_eq!(run(numbers_host(main)).as_deref(), Ok("(-1, 0)"));
}

#[test]
fn imported_functions_are_values() {
    let main = "import util/numbers
import util/numbers.{double as twice}

fn apply(f: fn(Int) -> Int, n: Int) -> Int { f(n) }

fn pick(f: fn(Int, Int) -> Int) -> Int { f(3, 8) }

fn main() {
    (List.map([1, 2], numbers.double), apply(twice, 4), pick(numbers.max))
}
";
    assert_eq!(run(numbers_host(main)).as_deref(), Ok("([2, 4], 8, 8)"));
}

#[test]
fn errors_cross_modules_with_their_identity() {
    // Same-named errors from two modules are distinct; the qualified and the
    // selectively imported spelling name one error.
    let main = "import util/numbers
import util/numbers.{TooBig}
import util/words

fn checked(n: Int) -> Result<Int, numbers.TooBig> {
    numbers.bounded(n, 10)!
}

fn label(r: Result<Int, TooBig>) -> String {
    match r {
        Ok(n) => \"ok {n}\"
        Err(TooBig(limit)) => \"over {limit}\"
    }
}

fn main() {
    let caught = match numbers.bounded(50, 7) {
        Ok(value) => value
        Err(numbers.TooBig(limit)) => limit
    }
    (label(checked(3)), label(checked(30)), caught, numbers.bounded(99, 1))
}
";
    assert_eq!(
        run(numbers_host(main)).as_deref(),
        Ok("(\"ok 3\", \"over 10\", 7, Err(TooBig(1)))")
    );
    // `words.TooBig` is not `numbers.TooBig`.
    let main = "import util/numbers\nimport util/words\nfn f(n: Int) -> Result<Int, words.TooBig> { numbers.bounded(n, 1)! }\nfn main() { f(1) }";
    run(numbers_host(main)).expect_err("distinct errors");
    // An error another module declares needs an import.
    let main =
        "import util/numbers\nfn main() { match numbers.bounded(5, 1) { Err(TooBig(l)) => l } }";
    rejects(numbers_host(main), "TooBig is not declared or imported in module main");
}

#[test]
fn inferred_effects_cross_modules() {
    let main = "import util/words.{shout, Log}

impl quiet() for Log {
    Note(_) => ()
}

// Inferred: requires Log, through `shout`.
fn twice(text: String) {
    shout(shout(text))
}

fn main() {
    twice(\"hi\") given quiet()
}
";
    assert_eq!(run(numbers_host(main)).as_deref(), Ok("\"hi!!\""));
    // Unhandled, the inferred requirement reaches `main`.
    let main = "import util/words\nfn main() { words.shout(\"x\") }";
    let errors = run(numbers_host(main)).expect_err("needs Log");
    assert!(errors[0].contains("requires host capabilities"), "{errors:?}");
}

#[test]
fn linked_names_read_as_their_modules_spell_them() {
    let host = numbers_host(
        "import util/numbers\nimport util/words\nfn main() -> Int { numbers.max(1, words.max(\"a\", \"b\")) }",
    );
    let errors = run(host).expect_err("String is not Int");
    assert!(errors.iter().all(|e| !e.contains('@')), "{errors:?}");
    let linked = load_graph(&mut numbers_host("import util/numbers\nfn main() { 1 }"), "main")
        .expect("links");
    let entry = Some(0);
    assert_eq!(
        linked.source_names("max@util/numbers and TooBig@util/numbers", entry),
        "numbers.max and numbers.TooBig"
    );
    let inside = linked.sources.iter().nth(1).map(|(base, _)| base + 1);
    assert_eq!(
        linked.source_names("expected TooBig@util/numbers, found Int", inside),
        "expected TooBig, found Int"
    );
    assert_eq!(linked.source_names("a @ b, x@", entry), "a @ b, x@");
}

/// A host made of two callbacks, as an embedder writes one.
struct Callbacks<R, L> {
    resolve: R,
    load: L,
}

impl<R, L> telos_modules::ModuleHost for Callbacks<R, L>
where
    R: FnMut(Option<&ModuleId>, &str) -> Result<ModuleId, String>,
    L: FnMut(&ModuleId) -> Result<telos_modules::Loaded, String>,
{
    fn resolve(
        &mut self,
        importer: Option<&ModuleId>,
        specifier: &str,
    ) -> Result<ModuleId, String> {
        (self.resolve)(importer, specifier)
    }

    fn load(&mut self, module: &ModuleId) -> Result<telos_modules::Loaded, String> {
        (self.load)(module)
    }
}

/// Link, check and call `main` of a linked graph.
fn call_main(mut linked: telos_modules::Linked) -> String {
    let entry = linked.sources.iter().next().expect("the entry").1.clone();
    let decls = std::mem::take(&mut linked.program.decls);
    let program = telos::Program::from_parsed(&entry, telos_syntax::ast::Program { decls })
        .unwrap_or_else(|e| panic!("{:?}", e.diagnostic().map(|d| linked.render(d))));
    program.call("main", &[]).expect("main runs").to_string()
}

#[test]
fn the_examples_load_through_loader_callbacks() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules");
    for (dir, expected) in [("counter", "(10, 11)"), ("shapes", "(Ok(7), 3, 3, -2)")] {
        let dir = root.join(dir);
        let mut asked = Vec::new();
        let mut host = Callbacks {
            resolve: |importer: Option<&ModuleId>, specifier: &str| {
                asked.push((importer.map(ToString::to_string), specifier.to_owned()));
                Ok(ModuleId::new(specifier))
            },
            load: |module: &ModuleId| {
                let path = dir.join(format!("{module}.telos"));
                let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                Ok(telos_modules::Loaded { origin: path.display().to_string(), text })
            },
        };
        let linked = load_graph(&mut host, "main").unwrap_or_else(|r| panic!("{r:?}"));
        assert_eq!(call_main(linked), expected);
        // Each (importer, specifier) is asked once, the entry with no importer.
        assert_eq!(asked[0], (None, "main".to_owned()));
        let mut unique = asked.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), asked.len(), "{asked:?}");
    }
}

#[test]
fn importer_contexts_resolve_one_specifier_to_different_modules() {
    let files = [
        (
            "main",
            "import a/entry\nimport b/entry as other\nimport b/helper as same\nfn main() { (entry.go(), other.go(), same.tag()) }\n",
        ),
        ("a/entry", "import helper\npub fn go() { helper.tag() }\n"),
        ("b/entry", "import helper\npub fn go() { helper.tag() }\n"),
        ("a/helper", "pub fn tag() { \"a\" }\n"),
        ("b/helper", "pub fn tag() { \"b\" }\n"),
    ];
    let mut loads = Vec::new();
    let mut host = Callbacks {
        // `helper` is relative to the importer's directory; `b/helper` from `main`
        // and `helper` from `b/entry` are one module.
        resolve: |importer: Option<&ModuleId>, specifier: &str| {
            let dir = importer.and_then(|i| i.as_str().rsplit_once('/')).map(|(d, _)| d);
            Ok(ModuleId::new(match dir {
                Some(dir) if !specifier.contains('/') => format!("{dir}/{specifier}"),
                _ => specifier.to_owned(),
            }))
        },
        load: |module: &ModuleId| {
            loads.push(module.to_string());
            let (_, text) =
                files.iter().find(|(id, _)| *id == module.as_str()).ok_or("not found")?;
            Ok(telos_modules::Loaded { origin: format!("mem:{module}"), text: (*text).to_owned() })
        },
    };
    let linked = load_graph(&mut host, "main").unwrap_or_else(|r| panic!("{r:?}"));
    assert_eq!(call_main(linked), r#"("a", "b", "b")"#);
    loads.sort();
    assert_eq!(loads, ["a/entry", "a/helper", "b/entry", "b/helper", "main"]);
}

#[test]
fn a_host_denies_a_module_at_resolve_or_load() {
    let mut graph = ModuleGraph::new("main");
    let mut denied = 0;
    while !graph.is_complete() {
        for request in graph.pending() {
            match request {
                Request::Resolve { ticket, specifier, .. } if specifier == "secrets" => {
                    denied += 1;
                    graph.denied(ticket, "outside the sandbox").expect("outstanding");
                }
                Request::Resolve { ticket, specifier, .. } => {
                    graph.resolved(ticket, ModuleId::new(specifier)).expect("outstanding");
                }
                Request::Load { ticket, module } if module.as_str() == "keys" => {
                    denied += 1;
                    graph.denied(ticket, "keys may not be read").expect("outstanding");
                }
                Request::Load { ticket, module } => {
                    assert_eq!(module.as_str(), "main");
                    let text = "import secrets\nimport keys\nfn main() { 1 }\n";
                    graph.loaded(ticket, "main.telos", text).expect("outstanding");
                }
            }
        }
    }
    assert_eq!(denied, 2);
    let rejected = graph.link().expect_err("denied");
    let rendered: Vec<String> =
        rejected.diagnostics.iter().map(|d| rejected.sources.render(d)).collect();
    assert_eq!(
        rendered,
        [
            "main.telos:1:8: error[module-denied]: cannot resolve module secrets: outside the sandbox",
            "main.telos:2:8: error[module-denied]: cannot load module keys: keys may not be read",
        ]
    );
}

#[test]
fn structural_heads_respect_opaque_imports() {
    let main = r#"import users
effect Name<T> = | name(x: T) -> String
impl<k,T,R> Name<{ [k](T), ..R } as U> { name(x) => k }
fn main() -> String requires {} { Name.name(users.make()) }
"#;
    let users = "pub type User = | Secret(Int)\npub fn make() -> User { Secret(1) }";
    assert_eq!(
        run(MemoryHost::new().with("users", users).with("main", main)).as_deref(),
        Ok("\"Secret\"")
    );
    let opaque = users.replace("pub type", "pub opaque type");
    rejects(MemoryHost::new().with("users", &opaque).with("main", main), "Name");
}

#[test]
fn imported_codec_cannot_reveal_an_opaque_constructor() {
    let users = "pub opaque type User = | Secret(Int)\npub fn make() -> User { Secret(1) }";
    let main = r#"import users
import std/codec.{encode}
fn main() requires {} { encode(users.make()) }
"#;
    rejects(MemoryHost::new().with("users", users).with("main", main), "Codec");
    assert_eq!(
        run(MemoryHost::new().with("users", users.replace("opaque ", "")).with("main", main))
            .as_deref(),
        Ok(r#"Object([("Secret", Integer(1))])"#)
    );
}

#[test]
fn a_public_catalog_cannot_inherit_private_operations() {
    let api = "effect Private = | secret -> Int\npub effect Public = | ..Private | hello -> Bool";
    let main = r#"import api.{Public}
import std/protocol.{Protocol}
fn catalog() requires p: Protocol<Public> { p.catalog(3) }
fn main() requires {} { catalog() }
"#;
    rejects(MemoryHost::new().with("api", api).with("main", main), "private effect Private");
}
