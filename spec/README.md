# Telos language specification

Working draft 0.1, "Direct effects and scoped implementations". This directory is the
editable copy of the specification, split into chapter files.
The [implementation in Blood](../blood/README.md)
implements Telos for native hosts and WebAssembly. See the
[implementation status](../docs/implementation.md) for coverage and known gaps.

Start with [`00-introduction.md`](00-introduction.md) for the status words (**Core**,
**Proposed**, **Open**), then read the chapters in order. The index below links every
chapter file and every `##` and `###` heading.

## Reading map

- **Language basics**: chapters 1 to 4 ([script](01-complete-script.md),
  [values and types](02-values-blocks-types.md), [direct calls](03-direct-calls.md),
  [scoped calls](04-scoped-calls.md)).
- **Effects and implementations**: chapters 5 to 7
  ([declarations](05a-effect-declarations.md), [generic effects and rows](05b-generic-effects-and-rows.md),
  [parameterized handlers](06a-parameterized-handlers.md),
  [handler lifetimes and machines](06b-handler-lifetimes-and-machines.md),
  [continuations](07-continuations.md)).
- **Errors and concurrency**: chapters [8](08-errors.md) and [9](09-concurrency.md).
- **Embedding, lowering and the library boundary**: chapters
  [10](10a-embedding-contract.md) ([lowering and SSA](10b-lowering-and-ssa.md)) and
  [11](11-library-and-dsl.md), including [modules and dynamic loading](11b-modules.md).
- **Acceptance cases**: chapter 12, grouped by subject in the `12a`..`12j` files, starting at
  [the base cases](12a-acceptance-basic.md).
- **Open questions and references**: chapter 13
  ([decisions](13-decisions-and-references.md#13-decisions-for-the-next-revision),
  [design references](13-decisions-and-references.md#design-references)).

## Index

- [`00-introduction.md`](00-introduction.md): Front matter, title and conventions
- [`01-complete-script.md`](01-complete-script.md): 1. A complete script
  - [1. A complete script](01-complete-script.md#1-a-complete-script)
    - [1.1 Checkout with interchangeable implementations](01-complete-script.md#11-checkout-with-interchangeable-implementations)
- [`02-values-blocks-types.md`](02-values-blocks-types.md): 2. Values, blocks, and types
  - [2. Values, blocks, and types](02-values-blocks-types.md#2-values-blocks-and-types)
    - [2.1 Expressions and bindings](02-values-blocks-types.md#21-expressions-and-bindings)
    - [2.2 Control flow](02-values-blocks-types.md#22-control-flow)
    - [2.3 Data and evaluation order](02-values-blocks-types.md#23-data-and-evaluation-order)
    - [2.4 Deterministic execution](02-values-blocks-types.md#24-deterministic-execution)
    - [2.5 Garbage collection and observable lifetimes](02-values-blocks-types.md#25-garbage-collection-and-observable-lifetimes)
- [`03-direct-calls.md`](03-direct-calls.md): 3. Direct calls and delayed work
  - [3. Direct calls and delayed work](03-direct-calls.md#3-direct-calls-and-delayed-work)
    - [3.1 Partial application and closures](03-direct-calls.md#31-partial-application-and-closures)
    - [3.2 Pipelines](03-direct-calls.md#32-pipelines)
    - [3.3 Operations and answers](03-direct-calls.md#33-operations-and-answers)
    - [3.4 Supplying implementations with `given`](03-direct-calls.md#34-supplying-implementations-with-given)
- [`04-scoped-calls.md`](04-scoped-calls.md): 4. Scoped calls
  - [4. Scoped calls](04-scoped-calls.md#4-scoped-calls)
    - [4.1 Returning and propagating results](04-scoped-calls.md#41-returning-and-propagating-results)
    - [4.2 Resource lifetime](04-scoped-calls.md#42-resource-lifetime)
- [`05a-effect-declarations.md`](05a-effect-declarations.md): 5. Effect declarations and requirements (5.1–5.5)
  - [5. Effect declarations and requirements](05a-effect-declarations.md#5-effect-declarations-and-requirements)
    - [Function signatures](05a-effect-declarations.md#function-signatures)
    - [5.1 Local mutation](05a-effect-declarations.md#51-local-mutation)
    - [5.2 Escaping state](05a-effect-declarations.md#52-escaping-state)
    - [5.3 Records, collections and aliases](05a-effect-declarations.md#53-records-collections-and-aliases)
    - [5.4 Observational purity](05a-effect-declarations.md#54-observational-purity)
    - [5.5 Derived constraints](05a-effect-declarations.md#55-derived-constraints)
- [`05b-generic-effects-and-rows.md`](05b-generic-effects-and-rows.md): 5. Effect declarations and requirements (5.6–5.9)
    - [5.6 Generic effects and implementation selection](05b-generic-effects-and-rows.md#56-generic-effects-and-implementation-selection)
    - [5.7 Unified computation rows](05b-generic-effects-and-rows.md#57-unified-computation-rows)
    - [5.8 Row expansion and generic propagation](05b-generic-effects-and-rows.md#58-row-expansion-and-generic-propagation)
    - [5.9 Typed operation descriptions](05b-generic-effects-and-rows.md#59-typed-operation-descriptions)
- [`06a-parameterized-handlers.md`](06a-parameterized-handlers.md): 6. Parameterized handlers (6, 6.1)
  - [6. Parameterized handlers](06a-parameterized-handlers.md#6-parameterized-handlers)
    - [6.1 Installation and lookup](06a-parameterized-handlers.md#61-installation-and-lookup)
- [`06b-handler-lifetimes-and-machines.md`](06b-handler-lifetimes-and-machines.md): 6. Parameterized handlers (6.2–6.5)
    - [6.2 Resource-backed handlers](06b-handler-lifetimes-and-machines.md#62-resource-backed-handlers)
    - [6.3 Scoped lifetimes](06b-handler-lifetimes-and-machines.md#63-scoped-lifetimes)
    - [6.4 Inferred capture tracking](06b-handler-lifetimes-and-machines.md#64-inferred-capture-tracking)
    - [6.5 Machines: state-dependent implementations](06b-handler-lifetimes-and-machines.md#65-machines-state-dependent-implementations)
- [`07-continuations.md`](07-continuations.md): 7. One-shot continuations
  - [7. One-shot continuations](07-continuations.md#7-one-shot-continuations)
    - [7.1 Scoped control transfers](07-continuations.md#71-scoped-control-transfers)
    - [7.2 Shared propagation semantics](07-continuations.md#72-shared-propagation-semantics)
- [`08-errors.md`](08-errors.md): 8. Expected errors and failure
  - [8. Expected errors and failure](08-errors.md#8-expected-errors-and-failure)
    - [8.1 Error identity](08-errors.md#81-error-identity)
    - [8.2 Results and propagation](08-errors.md#82-results-and-propagation)
    - [8.3 Function and callback boundaries](08-errors.md#83-function-and-callback-boundaries)
    - [8.4 Recovery](08-errors.md#84-recovery)
    - [8.5 Reification, forwarding and diagnostics](08-errors.md#85-reification-forwarding-and-diagnostics)
    - [8.6 Capturing several operations](08-errors.md#86-capturing-several-operations)
- [`09-concurrency.md`](09-concurrency.md): 9. Structured concurrency and cleanup
  - [9. Structured concurrency and cleanup](09-concurrency.md#9-structured-concurrency-and-cleanup)
    - [9.1 Expected child failures](09-concurrency.md#91-expected-child-failures)
    - [9.2 Mutation across fibers](09-concurrency.md#92-mutation-across-fibers)
    - [9.3 Deterministic scheduling](09-concurrency.md#93-deterministic-scheduling)
    - [9.4 Scoped actors](09-concurrency.md#94-scoped-actors)
    - [9.5 Selective waiting](09-concurrency.md#95-selective-waiting)
    - [9.6 Delegated tasks](09-concurrency.md#96-delegated-tasks)
    - [9.7 Acquiring and releasing](09-concurrency.md#97-acquiring-and-releasing)
- [`10a-embedding-contract.md`](10a-embedding-contract.md): 10. Embedding contract (10–10.6)
  - [10. Embedding contract](10a-embedding-contract.md#10-embedding-contract)
    - [10.1 Optional host durability](10a-embedding-contract.md#101-optional-host-durability)
    - [10.2 Which operations are durable?](10a-embedding-contract.md#102-which-operations-are-durable)
    - [10.3 History, dispatch and crash recovery](10a-embedding-contract.md#103-history-dispatch-and-crash-recovery)
    - [10.4 Scopes, scheduling and host controls](10a-embedding-contract.md#104-scopes-scheduling-and-host-controls)
    - [10.5 Memory across restarts](10a-embedding-contract.md#105-memory-across-restarts)
    - [10.6 Native embedding and WebAssembly targets](10a-embedding-contract.md#106-native-embedding-and-webassembly-targets)
- [`10b-lowering-and-ssa.md`](10b-lowering-and-ssa.md): 10. Embedding contract (10.7)
    - [10.7 Continuation-based SSA](10b-lowering-and-ssa.md#107-continuation-based-ssa)
- [`11-library-and-dsl.md`](11-library-and-dsl.md): 11. Library and DSL boundary
  - [11. Library and DSL boundary](11-library-and-dsl.md#11-library-and-dsl-boundary)
    - [11.1 Testing with scoped implementations](11-library-and-dsl.md#111-testing-with-scoped-implementations)
    - [11.2 Testing a component](11-library-and-dsl.md#112-testing-a-component)
    - [11.3 Time, exploration and replay](11-library-and-dsl.md#113-time-exploration-and-replay)
    - [11.4 Typed expectations and commands](11-library-and-dsl.md#114-typed-expectations-and-commands)
- [`11b-modules.md`](11b-modules.md): 11.5–11.6 Modules and dynamic loading
    - [11.5 Static modules](11b-modules.md#115-static-modules)
    - [11.6 Dynamic loading](11b-modules.md#116-dynamic-loading)
- [`12a-acceptance-basic.md`](12a-acceptance-basic.md): 12. Acceptance examples: base cases
  - [12. Acceptance examples](12a-acceptance-basic.md#12-acceptance-examples)
- [`12b-acceptance-durability-determinism-targets.md`](12b-acceptance-durability-determinism-targets.md): 12.1–12.3 Durability, determinism, cross-target
    - [12.1 Durable profile acceptance examples](12b-acceptance-durability-determinism-targets.md#121-durable-profile-acceptance-examples)
    - [12.2 Determinism and collection acceptance examples](12b-acceptance-durability-determinism-targets.md#122-determinism-and-collection-acceptance-examples)
    - [12.3 Cross-target acceptance examples](12b-acceptance-durability-determinism-targets.md#123-cross-target-acceptance-examples)
- [`12c-acceptance-lowering-and-capture.md`](12c-acceptance-lowering-and-capture.md): 12.4–12.6 Continuation IR, handler environments, capture tracking
    - [12.4 Continuation IR and handler control examples](12c-acceptance-lowering-and-capture.md#124-continuation-ir-and-handler-control-examples)
    - [12.5 Handler environments and evidence passing](12c-acceptance-lowering-and-capture.md#125-handler-environments-and-evidence-passing)
    - [12.6 Capture tracking and derived constraints](12c-acceptance-lowering-and-capture.md#126-capture-tracking-and-derived-constraints)
- [`12d-acceptance-resolution-and-completion.md`](12d-acceptance-resolution-and-completion.md): 12.7–12.9 Implementation resolution, optionality, completion modes
    - [12.7 Unified implementation resolution](12d-acceptance-resolution-and-completion.md#127-unified-implementation-resolution)
    - [12.8 Optionality, errors and effects](12d-acceptance-resolution-and-completion.md#128-optionality-errors-and-effects)
    - [12.9 Completion modes and forwarding](12d-acceptance-resolution-and-completion.md#129-completion-modes-and-forwarding)
- [`12e-acceptance-rows-and-interfaces.md`](12e-acceptance-rows-and-interfaces.md): 12.10–12.15 Computation rows, expansion, interface projection, operation records
    - [12.10 Unified computation rows](12e-acceptance-rows-and-interfaces.md#1210-unified-computation-rows)
    - [12.11 Signature lists](12e-acceptance-rows-and-interfaces.md#1211-signature-lists)
    - [12.12 Expansion across row categories](12e-acceptance-rows-and-interfaces.md#1212-expansion-across-row-categories)
    - [12.13 Variant expansion and named error sets](12e-acceptance-rows-and-interfaces.md#1213-variant-expansion-and-named-error-sets)
    - [12.14 Interface projection and forwarding](12e-acceptance-rows-and-interfaces.md#1214-interface-projection-and-forwarding)
    - [12.15 Operation records and extraction](12e-acceptance-rows-and-interfaces.md#1215-operation-records-and-extraction)
- [`12f-acceptance-implementations-and-testing.md`](12f-acceptance-implementations-and-testing.md): 12.16–12.20 Scoped implementations, testing contracts, operation descriptions
    - [12.16 Scoped implementation supply](12f-acceptance-implementations-and-testing.md#1216-scoped-implementation-supply)
    - [12.17 Implementation expressions](12f-acceptance-implementations-and-testing.md#1217-implementation-expressions)
    - [12.18 Parameterized implementation expressions](12f-acceptance-implementations-and-testing.md#1218-parameterized-implementation-expressions)
    - [12.19 Testing contracts](12f-acceptance-implementations-and-testing.md#1219-testing-contracts)
    - [12.20 Operation descriptions](12f-acceptance-implementations-and-testing.md#1220-operation-descriptions)
- [`12g-acceptance-calls-and-pipelines.md`](12g-acceptance-calls-and-pipelines.md): 12.21–12.22 Partial application, pipelines
    - [12.21 Partial application and callable refinements](12g-acceptance-calls-and-pipelines.md#1221-partial-application-and-callable-refinements)
    - [12.22 Pipelines](12g-acceptance-calls-and-pipelines.md#1222-pipelines)
- [`12h-acceptance-concurrency.md`](12h-acceptance-concurrency.md): 12.23–12.24 Scoped actors, selective waiting
    - [12.23 Scoped actors](12h-acceptance-concurrency.md#1223-scoped-actors)
    - [12.24 Selective waiting](12h-acceptance-concurrency.md#1224-selective-waiting)
- [`12i-acceptance-patterns-machines-aliases.md`](12i-acceptance-patterns-machines-aliases.md): 12.25–12.28 Operation constructors, direct calls, machines, alias patterns
    - [12.25 Operation constructors and implementation patterns](12i-acceptance-patterns-machines-aliases.md#1225-operation-constructors-and-implementation-patterns)
    - [12.26 Direct calls and inferred requirements](12i-acceptance-patterns-machines-aliases.md#1226-direct-calls-and-inferred-requirements)
    - [12.27 Machines](12i-acceptance-patterns-machines-aliases.md#1227-machines)
    - [12.28 Alias patterns](12i-acceptance-patterns-machines-aliases.md#1228-alias-patterns)
- [`12j-acceptance-modules.md`](12j-acceptance-modules.md): 12.29 Modules and dynamic loading
    - [12.29 Modules and dynamic loading](12j-acceptance-modules.md#1229-modules-and-dynamic-loading)
- [`12k-acceptance-integers.md`](12k-acceptance-integers.md): 12.30 Integer types
    - [12.30 Integer types](12k-acceptance-integers.md#1230-integer-types)
- [`13-decisions-and-references.md`](13-decisions-and-references.md): 13. Decisions for the next revision; design references
  - [13. Decisions for the next revision](13-decisions-and-references.md#13-decisions-for-the-next-revision)
    - [Design references](13-decisions-and-references.md#design-references)

## Layout and conventions

- File names are `NN-topic.md` (or `NNx-topic.md` where a chapter is split), sorted in reading
  order. Concatenating the files in name order, with the navigation blocks removed, gives the
  whole specification in its original order.
- Chapters 5, 6 and 10 are split at `###` boundaries, and chapter 12 is split by subject at
  `###` boundaries. Every file contains whole sections only. Section numbers (for example
  "§6.5") are unchanged and still appear as plain text; use the index above to find the file.
- Each file opens and ends with a navigation block between `<!-- spec-nav:start -->` and
  `<!-- spec-nav:end -->` markers; `00-introduction.md` has only the closing block because it
  starts with front matter. Those blocks are the only text that is not specification content.
- Section references such as "§10.6" in the text were left as written, not turned into links,
  to keep the wording exact.

## Provenance

Imported from a Markdown working draft (`spec.md`, front matter
`source: language-spec-v0.1`, `version: "0.1"`, `date: 2026-12-13`) kept outside this
repository. The import is verbatim: 3402 lines, SHA-256 of the original file

```text
60444e38fb6d0f990733a9132b441bcea782b99a5582e6776dd3dd05b9c18297
```

This repository copy is now the one to edit. Nothing here syncs it with the original or
publishes it anywhere, and later edits to either copy are not carried to the other.

## Maintenance

- Edit the chapter files directly. When you add, remove or rename a file, or change a
  `##`/`###` heading, update the index above and the navigation blocks in the neighbouring
  files, keeping each title in the navigation links identical to its index entry.
- Run `mise run check:spec` (or `node scripts/check-spec.js`) after editing. It checks that
  navigation matches file order, code fences balance, top-level sections run in order, every
  relative link and `#anchor` in `spec/` resolves, no heading is twice in one file, and the
  index lists every chapter and heading.
- To confirm that the split itself lost nothing, compare against the original with
  `node scripts/check-spec.js --source PATH/TO/spec.md`. This passes only while this copy
  still equals the original, so it is an import-time check.
