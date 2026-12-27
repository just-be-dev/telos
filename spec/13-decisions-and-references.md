<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.30 Integer types](12k-acceptance-integers.md)
<!-- spec-nav:end -->

## 13. Decisions for the next revision

1. **Handler answers.** Specify general answer-changing handler syntax and generic callback inference when the outer result shape is unknown.
2. **Ownership.** How are affine callbacks, suspended scopes and cancellation rights represented in source types?
3. **State and inference.** Specify the conservative escape analysis and generalization rules for mutable bindings. Explicit state regions and separate read/write rows are deferred.
4. **Concurrency.** How should handlers declare shareability, how can providers bound registration and cleanup costs under `coordinate` (§9.5.3), and how should the primary failure be selected for mixed causes?
5. **Surface syntax.** Finalize error patterns, diagnostic metadata, standalone closure shorthand, multi-effect handlers and standalone identity creation.
6. **Embedding.** Define the smallest host API that can register operations, inspect requirements, suspend, resume and cancel a script.
7. **Durability.** Specify the optional host journal, operation registration contracts, recovery tests and history compatibility policy in §§10.1–10.5.
8. **Determinism and memory.** Integer semantics are settled in §2.3.9. Fix portable `Float` semantics, collection traversal rules, logical scheduling points, native root APIs and memory accounting.
9. **Backends.** Prototype the shared suspension protocol on native bytecode and direct Wasm (§10.6). Direct ahead-of-time native machine code generation remains open.
10. **Semantic core.** Formalize the typing rules for handler control and continuations (§§6–7). Test scoped operation arguments, closure capture and row polymorphism in a static checker. Test suspension during cleanup and fiber-local control targets.
11. **Capture inference.** Specify recursive summary inference, generalization, native retention contracts and module encoding. Defer capture annotations, general lifetime syntax, explicit boxes and flow-sensitive mutation analysis.
12. **Optimization and portability.** Specify how transformations preserve diagnostic occurrences and logical metering. Explore explicit library memoization and host validation of portable snapshots. Automatic memoization remains deferred.
13. **Foundational operations.** Decide which built-in arithmetic, equality, ordering and hashing operations admit local overrides. Specify how library APIs enforce pure, reusable strategies and document laws that the checker cannot prove.
14. **Completion polymorphism.** Finalize newline handling for postfix `*` and investigate adding absence to an unknown computation row. General row arithmetic and explicit subtraction remain deferred. User-defined propagation and dedicated local absence boundaries remain deferred.
15. **Variant rows.** Defer variant-row group patterns, open variant-row canonical implementations and additional ownership rules for structural unions.
16. **Effect interfaces.** Defer open operation rows and independent operation-level requirements. Test projected and forwarded operations with answer-changing handlers and asynchronous cleanup.
17. **Installer types.** Finalize argument lists and installation contracts inside `Impl<…>`. Explore explicit generic binders and restricted or answer-changing contracts.
18. **Operation descriptions.** Investigate instance-bound requests, generic interception and scoped stepwise inspection of a whole computation. Specify cancellation during inspection before exposing suspended work.
19. **State machines.** Settled for §6.5: they are a library and not a declaration. A `machine` declaration was there because one step had to answer operations of different types. A function can stay generic as a value now (§5.10), so an ordinary implementation does it, and the keyword is out. Decide whether the checker refuses a request to the same installation where it can see one.
20. **Collections.** Settled for §5.3.1: zero-based `List` indexing, `List.filled`, `List.get` and indexed places, and for §2.3.10: only a `List` spreads, a list pattern has at most one `..`, and `[k]` as a whole arm is a list of one item where a list is matched. Decide compound assignment to places, slices, and whether an out-of-range index stays a defect once panic syntax is settled (§2.2). Deferred for `for` (§2.2): loops over producers that push their items, and a cleanup step in `Iterate`. Until then a scope around the loop releases what the source holds (§9.7).
21. **Numbers.** Settled for §2.3.9: `Int` is unbounded on every target, fixed-width types are opt-in, their overflow is a defect and all conversions are written. §2.3.13 proposes the conversions between `Int` and `Float`. Decide `Float` widths, hexadecimal and grouped literals, a packed byte sequence and an interface for code generic over integer types.
22. **Operators.** Settled for §2.3.11: `==` and text ask a type's own `Equal` and `Display`, a type has one `Equal` that only computes, and strings order by scalar value. Decide an `Order` for other types, which would let `<` and sorting work on any of them, and other operators.

### Design references

The [Effect UI testing guide](https://github.com/Effect-TS/ui/blob/main/ai-docs/src/10_ui/50_testing.ts), [Steps](https://effect.website/docs/v4/api/effect/ui/testing/Steps) and [Story](https://effect.website/docs/v4/api/effect/ui/testing/Story) inform §§11.1–11.3.

[Effect's computation type](https://effect.website/docs/v3/getting-started/the-effect-type) and [layers](https://effect.website/docs/v3/requirements-management/layers) inspired the tracking of results, failures and requirements, and the composition of scoped implementations.


Richard Kelsey’s [A Correspondence between Continuation Passing Style and Static Single Assignment Form](https://bernsteinbear.com/assets/img/kelsey-ssa-cps.pdf) provides background on restricted CPS and SSA. The delimited capture and ownership rules above are language-specific proposals.

Xie and Leijen, [Generalized Evidence Passing for Effect Handlers](https://www.microsoft.com/en-us/research/wp-content/uploads/2021/03/multip-tr-v2.pdf), provides background on separating capability selection from multi-prompt control. The affine and resource rules in §§6–7 are specific to this design.

Indexed lists (§5.3.1) draw on [OCaml's `Array`](https://ocaml.org/manual/5.2/api/Array.html) (zero-based, `Invalid_argument` out of range, and the aliasing warning on `Array.make` that value semantics avoids), [OCaml's `List.nth_opt`](https://ocaml.org/manual/5.2/api/List.html), [Gleam's `list` module](https://hexdocs.pm/gleam_stdlib/gleam/list.html) (immutable lists, `repeat`, no indexing operator), [Rust slices](https://doc.rust-lang.org/std/primitive.slice.html) (panicking `[]` beside `get` returning an option), [Swift arrays](https://developer.apple.com/documentation/swift/array) (value semantics with copy-on-write) and [Python's assignment statement](https://docs.python.org/3/reference/simple_stmts.html#assignment-statements) (evaluation order for subscription targets). List spread and patterns (§2.3.10) draw on [JavaScript's spread syntax](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Spread_syntax), [Rust's slice patterns](https://doc.rust-lang.org/reference/patterns.html#slice-patterns) and [Gleam's list patterns](https://tour.gleam.run/flow-control/list-patterns/). [docs/indexed-lists.md](../docs/indexed-lists.md) records the rationale.

[Effekt on captures](https://effekt-lang.org/tour/captures) and [Scala tracked capabilities](https://docs.scala-lang.org/scala3/reference/experimental/capture-checking/overview.html) offer related designs. Section 6.4 retains first-class closures and infers summaries.

<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.30 Integer types](12k-acceptance-integers.md)
<!-- spec-nav:end -->
