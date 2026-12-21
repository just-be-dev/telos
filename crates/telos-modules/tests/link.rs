//! The linker's name resolution over every syntactic form that can name another
//! module's declaration: descriptions, machines, nested and forwarding impls,
//! effect identities through aliases and re-exports, and determinism.

use telos_modules::{MemoryHost, ModuleGraph, ModuleId, Request, load_graph};

/// Link, check and call `entry` of `main`; the rendered result or diagnostics.
fn call(mut host: MemoryHost, entry: &str) -> Result<String, Vec<String>> {
    let mut linked = match load_graph(&mut host, "main") {
        Ok(linked) => linked,
        Err(rejected) => {
            return Err(rejected.diagnostics.iter().map(|d| rejected.sources.render(d)).collect());
        }
    };
    let source = linked.sources.iter().next().expect("the entry").1.clone();
    let parsed =
        std::mem::replace(&mut linked.program, telos_syntax::ast::Program { decls: Vec::new() });
    let program = match telos::Program::from_parsed(&source, parsed) {
        Ok(program) => program,
        Err(e) => {
            let d = e.diagnostic().expect("a diagnostic");
            return Err(vec![linked.render(d)]);
        }
    };
    program.call(entry, &[]).map(|v| v.to_string()).map_err(|e| vec![format!("{e:?}")])
}

fn run(host: MemoryHost) -> Result<String, Vec<String>> {
    call(host, "main")
}

fn rejects(host: MemoryHost, needle: &str) -> Vec<String> {
    let errors = run(host).expect_err("rejected");
    assert!(errors.iter().any(|e| e.contains(needle)), "{needle:?} not in {errors:#?}");
    errors
}

const DIRECTORY: &str = "pub effect Directory =
    | Find(id: Int) -> Int
    | Count -> Int

pub impl directory() for Directory {
    Find(id) => id * 10
    Count => 0
}
";

#[test]
fn descriptions_and_request_patterns_name_imported_effects() {
    let main = "import dir
import dir.{Directory as D, directory}

fn answer<A>(request: Effect<dir.Directory, A>) -> A {
    match request {
        dir.Directory.Find(id) => id + 1
        D.Count => 0
    }
}

fn main() {
    let qualified = Effect<dir.Directory>.Find(4)
    let renamed = Effect<D>.Find(5)
    (answer(qualified), answer(renamed), Effect.perform(Effect<D>.Find(2)) given directory())
}
";
    let host = MemoryHost::new().with("dir", DIRECTORY).with("main", main);
    assert_eq!(run(host).as_deref(), Ok("(5, 6, 20)"));
}

#[test]
fn descriptions_inside_a_library_module() {
    let lib = "import dir.{Directory}

pub fn described(n: Int) -> Effect<Directory, Int> {
    Effect<Directory>.Find(n)
}

pub fn inspect<A>(request: Effect<Directory, A>) -> Int {
    match request {
        Directory.Find(id) => id
        Directory.Count => -1
    }
}
";
    let main = "import dir.{directory}
import lib

fn main() {
    (lib.inspect(lib.described(3)), Effect.perform(lib.described(4)) given directory())
}
";
    let host = MemoryHost::new().with("dir", DIRECTORY).with("lib", lib).with("main", main);
    assert_eq!(run(host).as_deref(), Ok("(3, 40)"));
}

const SWITCHES: &str = "type Mode = | Off | On

pub effect Meter =
    | Add(amount: Int)
    | Read -> Int

fn offset() -> Int { 100 }

// The inline form declares `Toggle`; its states shadow the constructors of `Mode`.
pub machine toggle() {
    effect =
        | Flip
        | Peek -> Bool

    state =
        | Off
        | On

    initial Off

    Off, Flip => On
    On, Flip => Off
    Off, Peek => (Off, false)
    On, Peek => (On, true)
}

// `state = T` and a private helper in setup.
pub machine meter(start: Int) for Meter {
    state = Int

    let base = offset()

    initial base + start

    n, Add(k) => n + k
    n, Read => (n, n)
}

pub fn mode(on: Bool) -> Mode {
    on ? { On } ?? { Off }
}
";

#[test]
fn machines_in_a_library_module() {
    let main = "import switches
import switches.{Toggle, Meter as M}

fn flipped() -> (Bool, Bool) requires Toggle {
    let before = Toggle.Peek
    switches.Toggle.Flip
    (before, Toggle.Peek)
}

fn metered() -> Int requires M {
    M.Add(5)
    switches.Meter.Read
}

fn main() {
    (flipped() given switches.toggle(), metered() given switches.meter(1))
}
";
    let host = MemoryHost::new().with("switches", SWITCHES).with("main", main);
    assert_eq!(run(host).as_deref(), Ok("((false, true), 106)"));
}

#[test]
fn a_machine_for_an_imported_effect() {
    let lib = "import switches.{Meter}
import switches as s

pub machine doubling() for Meter {
    state = | Value(n: Int)

    initial Value(0)

    Value(n), Add(k) => Value(n + 2 * k)
    Value(n), Read => (Value(n), n)
}

pub machine tripling() for s.Meter {
    state = Int

    initial 0

    n, Add(k) => n + 3 * k
    n, Read => (n, n)
}
";
    let main = "import switches.{Meter}
import lib

fn use_meter() -> Int requires Meter {
    Meter.Add(2)
    Meter.Read
}

fn main() {
    (use_meter() given lib.doubling(), use_meter() given lib.tripling())
}
";
    let host = MemoryHost::new().with("switches", SWITCHES).with("lib", lib).with("main", main);
    assert_eq!(run(host).as_deref(), Ok("(4, 6)"));
}

const KV: &str = "pub effect Kv =
    | Read(key: String) -> Int
    | Write(key: String, value: Int) -> Unit

pub effect Log =
    | Info(message: String) -> Unit

pub impl memory() for Kv {
    mut stored = 0
    Read(key) => stored
    Write(key, value) => {
        stored = value
    }
}
";

#[test]
fn forwarding_impls_spread_imported_effects_and_bases() {
    // `..Kv` names the imported effect, `..base` a parameter: only the first renames.
    let lib = "import kv.{Kv, Log}
import kv as store

pub impl audited(base: Kv) for Kv {
    ..base

    Write(key, value) => {
        Log.Info(key)
        base.Write(key, value)
    }
}

pub impl audit_writes() for Kv {
    ..Kv

    Write(key, value) => {
        Log.Info(key)
        Kv.Write(key, value)
    }
}

pub impl qualified_writes() for store.Kv {
    ..store.Kv

    Write(key, value) => {
        store.Log.Info(key)
        store.Kv.Write(key, value + 1)
    }
}

impl quiet() for Log {
    Info(message) => ()
}

pub fn explicit_base() -> Int {
    (({
        Kv.Write(\"a\", 5)
        Kv.Read(\"a\")
    } given audited(raw)) given store.memory() as raw) given quiet()
}

pub fn outer_default() -> Int {
    (({
        Kv.Write(\"b\", 6)
        Kv.Read(\"b\")
    } given audit_writes()) given store.memory()) given quiet()
}

pub fn qualified() -> Int {
    (({
        Kv.Write(\"c\", 7)
        Kv.Read(\"c\")
    } given qualified_writes()) given store.memory()) given quiet()
}
";
    let main = "import lib

fn main() {
    (lib.explicit_base(), lib.outer_default(), lib.qualified())
}
";
    let host = MemoryHost::new().with("kv", KV).with("lib", lib).with("main", main);
    assert_eq!(run(host).as_deref(), Ok("(5, 6, 8)"));
}

#[test]
fn nested_impl_expressions_in_a_library_module() {
    // Implementation expressions inside functions and setup, closing over parameters,
    // private helpers and imported effects, with and without spreads.
    let lib = "import kv.{Kv, Log}

fn bump(n: Int) -> Int { n + 1 }

pub fn counted(start: Int) -> Int {
    let log = impl Log {
        Info(message) => ()
    }
    let doubled = impl(base: Kv) for Kv {
        ..base

        Write(key, value) => base.Write(key, bump(value * 2))
    }
    (({
        Kv.Write(\"k\", start)
        Log.Info(\"wrote\")
        Kv.Read(\"k\")
    } given doubled(inner)) given kv.memory() as inner) given log
}
";
    // `kv.memory` without importing `kv` qualified: rejected in the library.
    let host = MemoryHost::new()
        .with("kv", KV)
        .with("lib", lib)
        .with("main", "import lib\nfn main() { lib.counted(3) }");
    rejects(host, "lib.telos:18:35: error[unknown-name]: Unknown name kv");
    let lib = lib.replace("import kv.{Kv, Log}", "import kv\nimport kv.{Kv, Log}");
    let host = MemoryHost::new()
        .with("kv", KV)
        .with("lib", lib)
        .with("main", "import lib\nfn main() { lib.counted(3) }");
    assert_eq!(run(host).as_deref(), Ok("7"));
}

#[test]
fn included_effects_error_sets_and_generic_effects_keep_identity() {
    let base = "pub effect Reader<T> =
    | Ask -> T

pub effect Base =
    | Ping -> Int

pub error TooBig(n: Int)
pub error Negative
pub error Bounds = TooBig | Negative
";
    let lib = "import base
import base.{Base, Bounds}

pub effect Wide =
    | ..Base
    | Pong -> Int

pub error Wider = ..base.Bounds | Empty
pub error Empty

pub fn checked(n: Int) -> Result<Int, Wider> {
    n > 10 ? { Err(base.TooBig(n)) } ?? n < 0 ? { Err(base.Negative) } ?? { Ok(n) }
}

pub fn asked() -> Int requires base.Reader<Int> {
    base.Reader.Ask + 1
}

pub fn both() -> Int requires Wide {
    Wide.Ping + Wide.Pong
}
";
    let main = "import base.{Reader, TooBig, Negative}
import lib

impl wide() for lib.Wide {
    Ping => 1
    Pong => 2
}

impl reader() for Reader<Int> {
    Ask => 41
}

fn label(r: Result<Int, lib.Wider>) -> String {
    match r {
        Ok(n) => \"ok {n}\"
        Err(TooBig(n)) => \"too big {n}\"
        Err(Negative) => \"negative\"
        Err(lib.Empty) => \"empty\"
    }
}

fn main() {
    (label(lib.checked(11)), label(lib.checked(-1)), lib.asked() given reader(), lib.both() given wide())
}
";
    let host = MemoryHost::new().with("base", base).with("lib", lib).with("main", main);
    assert_eq!(run(host).as_deref(), Ok("(\"too big 11\", \"negative\", 42, 3)"));
}

#[test]
fn a_same_named_effect_in_another_module_is_a_different_effect() {
    // Two `Counter`s: an installer for one does not answer the other (§11.5, 12.29).
    let other = "pub effect Counter =\n    | Next -> Int\n\npub impl zero() for Counter {\n    Next => 0\n}\n";
    let counters = "pub effect Counter =\n    | Next -> Int\n";
    let main = "import counters.{Counter}
import other

fn next() -> Int requires Counter { Counter.Next }

fn main() { next() given other.zero() }
";
    let host = MemoryHost::new().with("counters", counters).with("other", other).with("main", main);
    // `other.zero()` answers only its own `Counter`: `main` still needs the other.
    let errors = run(host).expect_err("not callable");
    assert!(errors[0].contains("main requires host capabilities"), "{errors:#?}");
}

#[test]
fn locals_shadow_imports_in_every_binding_form() {
    // Each binder names something the module also imports; the local wins.
    let lib = "pub fn value() -> Int { 1 }\npub fn other() -> Int { 2 }\n";
    let main = "import lib.{value, other}

fn main() {
    let a = { let value = 10\n value }
    let b = match (20, 1) { (value, _) => value }
    let c = (fn(value: Int) { value })(30)
    let { other, ..rest } = { other: 40, more: 0 }
    mut d = 0
    for value in [50] { d = value }
    let e = match (60, 0) { (v, _) as value => v }
    (a, b, c, other, d, e, value())
}
";
    let host = MemoryHost::new().with("lib", lib).with("main", main);
    assert_eq!(run(host).as_deref(), Ok("(10, 20, 30, 40, 50, 60, 1)"));
}

/// Load `host`'s graph, answering every batch of requests in the order `order` picks.
fn link_answering(
    host: &MemoryHost,
    order: impl Fn(Vec<Request>) -> Vec<Request>,
) -> Result<telos_modules::Linked, telos_modules::Rejected> {
    let mut host = host.clone();
    let mut graph = ModuleGraph::new("main");
    loop {
        let pending = graph.pending();
        if pending.is_empty() {
            break;
        }
        for request in order(pending) {
            match request {
                Request::Resolve { ticket, importer, specifier, .. } => {
                    match telos_modules::ModuleHost::resolve(
                        &mut host,
                        importer.as_ref(),
                        &specifier,
                    ) {
                        Ok(id) => graph.resolved(ticket, id),
                        Err(reason) => graph.failed(ticket, reason),
                    }
                }
                Request::Load { ticket, module } => {
                    match telos_modules::ModuleHost::load(&mut host, &module) {
                        Ok(l) => graph.loaded(ticket, l.origin, l.text),
                        Err(reason) => graph.failed(ticket, reason),
                    }
                }
            }
            .expect("answer");
        }
    }
    graph.link()
}

#[test]
fn linking_is_deterministic_whatever_the_answer_order() {
    let lib =
        "import kv.{Kv}\nimport switches\npub fn read() -> Int requires Kv { Kv.Read(\"x\") }\n";
    let main = "import lib\nimport kv\nimport switches.{Meter}\nimport dir\n\nfn main() { lib.read() given kv.memory() }\n";
    let host = MemoryHost::new()
        .with("kv", KV)
        .with("switches", SWITCHES)
        .with("dir", DIRECTORY)
        .with("lib", lib)
        .with("main", main);
    let forward = link_answering(&host, |r| r).expect("links");
    let reversed = link_answering(&host, |mut r| {
        r.reverse();
        r
    })
    .expect("links");
    // One at a time, the last request first.
    let rotated = link_answering(&host, |mut r| {
        r.rotate_left(1);
        r
    })
    .expect("links");
    for other in [&reversed, &rotated] {
        assert_eq!(forward.program, other.program);
        assert_eq!(forward.modules, other.modules);
        let a: Vec<_> = forward.sources.iter().map(|(b, s)| (b, s.name().to_owned())).collect();
        let b: Vec<_> = other.sources.iter().map(|(b, s)| (b, s.name().to_owned())).collect();
        assert_eq!(a, b);
    }
    assert_eq!(
        forward.modules,
        ["kv", "switches", "lib", "dir", "main"].map(ModuleId::new),
        "dependencies first, in import order"
    );

    // Diagnostics too, in graph order.
    let bad = host
        .clone()
        .with("lib", "import kv.{Nope}\nimport switches.{Gone}\npub fn read() -> Int { lost() }\n");
    let render = |r: telos_modules::Rejected| -> Vec<String> {
        r.diagnostics.iter().map(|d| r.sources.render(d)).collect()
    };
    let forward = render(link_answering(&bad, |r| r).expect_err("rejected"));
    let reversed = render(
        link_answering(&bad, |mut r| {
            r.reverse();
            r
        })
        .expect_err("rejected"),
    );
    assert_eq!(forward, reversed);
    assert_eq!(forward.len(), 2, "{forward:#?}");
}

#[test]
fn typed_paths_respect_module_visibility_through_aliases() {
    let module = "pub opaque type Token<T> = | Make(T)\npub type Pair<T> = | Both(T,T)\n";
    let main = "import api\nfn main() { api.Pair<Int>.Both(1,2) }";
    let host = |main: &str| MemoryHost::new().with("api", module).with("main", main);
    assert_eq!(run(host(main)).as_deref(), Ok("Both(1, 2)"));
    rejects(host("import api\nfn main() { api.Token<Int>.Make(1) }"), "opaque");
    rejects(host("import api\ntype Alias = api.Token<Int>\nfn main() { Alias.Make(1) }"), "opaque");
}

/// A local in one module named like a function of the importer (`problem`) is not a use
/// of it: the importer's function does not join the module's generic functions in one
/// declaration group, so they stay generic for the call made with a `String` payload.
/// Found in `std/cli`, whose locals had been renamed to avoid it.
#[test]
fn locals_named_like_an_importers_functions_keep_generics_generic() {
    let lib = "pub type Box<A> = { item: A }

fn finish<A>(b: Box<A>) -> Box<A> {
    mut problem: String? = None
    problem == None ? {
        problem = Some(\"x\")
    }
    b
}

pub fn resolve<A>(b: Box<A>) -> Box<A> {
    mut problem: String? = None
    while problem == None {
        problem = Some(\"y\")
    }
    finish(b)
}
";
    let main = |body: &str| {
        format!(
            "import lib\n\nfn problem() -> String {{\n    {body}\n}}\n\nfn main() {{ problem() }}\n"
        )
    };
    let host = |main: String| MemoryHost::new().with("lib", lib).with("main", main);
    assert_eq!(run(host(main("lib.resolve({ item: \"s\" }).item"))).as_deref(), Ok("\"s\""));
    // The instantiation is still checked against its use.
    rejects(host(main("lib.resolve({ item: 1 }).item")), "expected String, found Int");
}

#[test]
fn reference_observer_sees_the_resolved_value_at_the_written_name() {
    let mut host = MemoryHost::new()
        .with("lib", "pub fn increment(n: Int) { n + 1 }")
        .with("main", "import lib\nimport lib.{increment as inc}\nfn shadow(inc: Int) { inc }\nfn main() { inc(lib.increment(2)) }");
    let mut uses = Vec::new();
    let linked = telos_modules::load_graph_with_references(
        &mut host,
        "main",
        telos_modules::Limits::default(),
        &mut |span, name| uses.push((span, name.to_owned())),
    )
    .expect("links");
    let written: Vec<_> = uses
        .iter()
        .map(|(span, target)| {
            let (source, local) = linked.sources.local(*span).expect("location");
            (source.slice(local).expect("written name"), target.as_str())
        })
        .collect();
    assert_eq!(written, [("inc", "increment@lib"), ("increment", "increment@lib")]);
    assert_eq!(linked.program, load_graph(&mut host, "main").expect("links").program);
}
