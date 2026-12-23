# Notes: porting telos-check

Blood 0.0.19 on Linux x86-64, clang-20. Commands run in `blood/`.

## Results

The Rust command is gone, and the scripts here that ran it with it: `parity_check.py`, `parity_compile.py`, `fuzz_check.py`,
`fuzz_complete.py` and `fuzz_integers.py` are at d20b3f1. `tools/golden.py` keeps what they established.

    blood test check                                         # unit tests
    blood build telos.main -o out/telos
    python3 tools/parity_check.py                            # the conformance and example files
    python3 tools/extract_programs.py /tmp/extracted         # 1,594 programs from Rust tests and Markdown
    python3 tools/parity_check.py /tmp/extracted/*.telos
    python3 tools/parity_check.py check/corners/*.telos      # programs for messages and branches nothing else reaches
    python3 tools/fuzz_integers.py --count 10000             # generated programs over the fixed-width integers (§2.3.9)
    python3 tools/fuzz_check.py --seed 21 --count 14000 FILE...   # token mutations, both binaries

Parity means byte-identical standard output (diagnostics with positions and text, every
declaration's type, the status) and the same exit status.

## What the parity numbers cover

Nothing is unported. No output of `telos check` shows the completions, the routed evidence, the row functions,
their evidence and their tails: `tools/parity_compile.py` compared them through the artifact's bytes, and
`tools/parity_elaboration.py`, `tools/parity_elab.py` and `tools/parity_lift.py` separately.

## Bugs of the Rust checker

`differences/checker.md` lists those fixed here, with a program for each; `tools/check_differences.py` checks them.

## The compiled program

`check.compile` makes the `CheckedProgram` of a report; `telos compile`, `telos inspect` and
`telos run` are the commands over it. What compared them with Rust:

    python3 tools/parity_compile.py                  # artifact bytes, stderr and status of `telos compile`
    python3 tools/parity_compile.py --interfaces     # every field of the signatures and interfaces
    python3 tools/parity_compile.py --inspect        # the host contract of `telos inspect`
    python3 tools/fuzz_check.py --artifacts --completions 0.5 --count 3000 FILE...   # mutated programs
    python3 tools/fuzz_complete.py --count 1500      # programs generated for completions (§8.3.2)
    python3 -I tools/conformance.py --source --bin out/telos-run                     # runs, from source

`tools/bench_check.py` times both checkers.

## Redesigns

1. No references into the AST in checker state: indices into `program.decls`, or owned copies
   (type declarations, effect signatures). Coverage rows own their patterns.
2. A trial (`Store.trial`) copies nothing but the equations and violations in force. Variables, rows and
   requirement rows are in tables that note an entry before it changes (`undo/table.blood`), and `Store.undo`
   puts those back. Rust copied the store, which was over half the time of checking a big file.
3. `ConfigTy` and `HandlerTy` are one struct. The seven walkers over `Ty` share `parts()`.
4. `Rc<Callable>` in the ownership pass is an index into an arena that only grows.
5. The ownership pass's `dyn Fn(&Expr) -> bool` became the checker's store and expression types,
   which the pass takes over (`CheckedTypes`). Asking for every expression beforehand took minutes
   on `type Grow<T> = | Leaf(T) | Node(Grow<(T, T)>)`, whose instances double at each step.
6. Trials: Rust clones the store and unifies in the copy, then again in the original. Here the
   store is unified directly and the trial undone when that fails, with the same result.
7. The call's test whether a parameter is ever named needs the callee's body; it is answered for
   every function before checking starts (`unused_params`).
8. The ownership pass repeats until nothing changes, as before, but a round analyzes a function or
   an implementation again only if a contract it asked for has changed. The findings of its last
   analysis are the ones reported, so they are the same. This works because a body learns of others
   only through contracts (`summary_of`, `clauses_of`), and a contract names no frame, installation
   or cell of the body it came from (`Analyzer.left`). A new way to look at another body has to go
   through `asked` too.
9. A canonical implementation's head is matched against a request directly, and two heads are first
   compared by shape: no instantiation and no trial for the pairs that can't match.
10. A module is parsed for its imports and for the program at once, at the place it will most likely
    get in the linked text. Only a module that ends up elsewhere is parsed a second time.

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

More limits, each with a repro that was run:

- Inside `for c in mut clauses`, a second loop `for p in c.pats { w.pattern(p) }` is `live_view` although `w` is another parameter. An index loop is accepted.
- `if m.lookup(k) ?? .None is .Some(r) { r.clone() }` leaves `r` unbound (`unbound_name`): bind the left side to a `let` first.
- `type Names = Map<str, u64>` is refused (`needs a rule after where`); there are no type aliases.
- `ident(n[1..n.len()])`, where `ident` clones its argument, is `view_escapes` when `n` comes from a matched payload; clone the slice first.
