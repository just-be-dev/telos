# Notes: porting telos-check

Blood 0.0.19 on Linux x86-64, clang-20. Commands run in `blood/`.

## Results

    blood test check                                         # 23 tests
    blood build telos.check.main -o out/check
    python3 tools/parity_check.py                            # the 340 conformance and example files
    python3 tools/extract_programs.py /tmp/extracted         # 1,594 programs from Rust tests and Markdown
    python3 tools/parity_check.py /tmp/extracted/*.telos
    python3 tools/parity_check.py check/corners/*.telos      # programs for messages and branches nothing else reaches
    python3 tools/fuzz_check.py --seed 21 --count 14000 FILE...   # token mutations, both binaries

Parity means byte-identical standard output (diagnostics with positions and text, every
declaration's type, the status) and the same exit status.

## What is unported

`check.gate` finds these before checking and prints `unported: <construct>` (exit 3); the few that
need more are found while checking and discard the report. Imports, module-qualified names and the
visibility rules belong to telos-modules. Signatures and host interfaces are not produced. No output
of `telos check` shows the completions, the routed evidence, the row functions, their evidence and
their tails: `tools/parity_elaboration.py`, `tools/parity_elab.py` and `tools/parity_lift.py`
compare those with Rust separately.

## Exponential summaries, in Rust too

The ownership pass recomputes the summaries of recursive functions at most 12 times, and a returned
tuple of two recursive calls doubles the summary each time (this program is ill-typed, its type is infinite; no accepted program of this kind was found, but only a few were tried):

    fn pair() { (next(), next()) }
    fn next() { (next(), pair()) }

`telos check` runs out of memory at 2 GB on this. The port follows the same algorithm: it answers
this one in 5 s, and also runs out of memory on a larger program of this shape.
need a type are found while checking and discard the report: generic effects, canonical
implementations, the traversal prelude (`Iterate`, `Reverse`, `reversed`), `for` over a source
whose type is open or is no list, range or view, request descriptions and patterns (`Effect<..>`),
`Effect.perform`, `Task`, `actor`, `Wait`, `File.open`, provision lists, implementation
expressions, `Impl<..>`, type-qualified members and constructors through an alias, record label
parameters, member rows, full rows (`-> B ..R`, `*`), named requirements. Imports, module-qualified
names and the visibility rules belong to telos-modules.

## Stack overflow, in Rust too

An arm that equates a rigid parameter with itself makes type relation loop; both checkers overflow the stack:

    effect C<T> = | Get -> T
    fn c<A>(x: Effect<C<A>, A>) -> A { match x { C.Get => "a" } }

## The compiled program

`check.compile` makes the `CheckedProgram` of a report; `telos.compile.main`, `telos.inspect.main` and
`telos.run.main FILE.telos` are the commands over it. What compares them with Rust:

    python3 tools/parity_compile.py                  # artifact bytes, stderr and status of `telos compile`
    python3 tools/parity_compile.py --interfaces     # every field of the signatures and interfaces
    python3 tools/parity_compile.py --inspect        # the host contract of `telos inspect`
    python3 tools/fuzz_check.py --artifacts --completions 0.5 --count 3000 FILE...   # mutated programs
    python3 tools/fuzz_complete.py --count 1500      # programs generated for completions (§8.3.2)
    python3 -I tools/conformance.py --source --bin out/telos-run                     # runs, from source

The interfaces of the prelude (`Iterate`, `Reverse`, `Wait`, `Reversed`), which Rust lists for every
program, are left out of `--interfaces` for a file only while the port does not list them.
A `for` whose source never returns (`for x in [return 1]`) keeps its `Iterate` requests in Rust's
tree; the port checks it and refuses to compile it. `tools/bench_check.py` times both checkers.

## Redesigns

1. No references into the AST in checker state: indices into `program.decls`, or owned copies
   (type declarations, effect signatures). Coverage rows own their patterns.
2. `Store.save`/`restore` copy variables, rows, requirement rows and equations, not the declaration
   tables Rust shares by `Rc`.
3. `ConfigTy` and `HandlerTy` are one struct. The seven walkers over `Ty` share `parts()`.
4. `Rc<Callable>` in the ownership pass is an index into an arena that only grows.
5. The ownership pass's `dyn Fn(&Expr) -> bool` became the checker's store and expression types,
   which the pass takes over (`CheckedTypes`). Asking for every expression beforehand took minutes
   on `type Grow<T> = | Leaf(T) | Node(Grow<(T, T)>)`, whose instances double at each step.
6. Trials: Rust clones the store and unifies in the copy, then again in the original. Here the
   store is unified directly and restored from a snapshot when that fails, with the same result.
7. The call's test whether a parameter is ever named needs the callee's body; it is answered for
   every function before checking starts (`unused_params`).

## Blood limits met, each with a repro that was run

**A struct holding a view of a tree cannot be passed `mut` beside a node of a tree.**

    struct Node { name: str, kids: Vec<Node> }
    struct Walker { program: view Node, seen: Vec<str> }
    fn walk(mut w: Walker, n: Node) {
        w.seen.push(n.name.clone())
        for k in n.kids { walk(mut w, k) }
    }

    [lower] unsupported ownership: BIR ownership rule LenderKilled: lender was overwritten or dropped while a loan was live (r:r.walk) at a.blood:6:5 (expr 7)

Without the `program` field it checks. This is the shape of nearly every method of the Rust
checker, so it decided the design.

**A payload matched in place keeps its owner borrowed** (Rust refuses this too): `match s.bound[0]
{ .Pair(a, _) => step(mut s, a.view()) .. }` is `live_view`. Copy first, as Rust's `prune` does.

**`.clone()` of a view is still a view.** With `fn g(move v: Vec<u64>)`, `g(b.view().clone())` for a
`b: Box<Vec<u64>>` is `type_mismatch: expected std.Vec<u64>, found view std.Vec<u64>`; `.to_owned()` copies.

**`try` takes a call with one failure type.** `let t = try std.sys.Fs.read_text("a")` is refused
("this call names 2"); annotating `Option<str>` accepts it and loses the reason.

**Closures cannot be stored or returned**, so Rust's helpers that take `impl FnOnce(&mut Self)` and
the pass that keeps a `dyn Fn` had to change shape (`second-class closure`).

**No panic with a message was found in std**; impossible cases return a neutral value or go through `let .. else`.

No miscompilation and no compiler crash was met in this layer. A full check of the package takes
about 5 s and a release build about 15 s.

## The rewrites around checking

`tools/parity_lift.py` compares every AST-to-AST pass with Rust by the artifact encoding of the whole program: after the lift, after each
specialization of member rows, after lowering, after the evidence and after the labels. The reference (`tools/reference/lift-ref`) compiles a copy
of telos-check's sources as its own modules, because the passes are private, and prints the checker's decisions they consume. With `--admit`
the Blood checker decides everything itself and the programs `admit` and `prepare` return are compared, completions included.

- Rust edits nodes through `&mut`. Here a pass takes a node's kind out with `std.mem.replace`, edits the payload and puts a kind back.
- Two post-order walks exist, as in Rust, and their orders differ (`check/visit.blood`): passes number what they make in visiting order, so the
  order shows in the result.
- The prelude is linked into every program, but `run_checker` takes it out again while generic effects are not ported, and `Checker.builtin_loop`
  records the evidence Rust finds for a loop over a list, a range or a view.

More limits, each with a repro that was run:

- Inside `for c in mut clauses`, a second loop `for p in c.pats { w.pattern(p) }` is `live_view` although `w` is another parameter. An index loop is accepted.
- `if m.lookup(k) ?? .None is .Some(r) { r.clone() }` leaves `r` unbound (`unbound_name`): bind the left side to a `let` first.
- `type Names = Map<str, u64>` is refused (`needs a rule after where`); there are no type aliases.
- `ident(n[1..n.len()])`, where `ident` clones its argument, is `view_escapes` when `n` comes from a matched payload; clone the slice first.
