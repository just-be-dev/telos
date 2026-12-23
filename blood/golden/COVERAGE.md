# What protects the tests of the Rust implementation

Every file with a `#[test]` in the Rust workspace, and where its assertions live once that implementation is gone.

- **recorded**: the programs are in `golden/programs/` or the repository, and `tools/golden.py` checks what the port says about them: the
  tree with every span, the text of `check --types`, signatures, the artifact (completions and evidence included), the contract, bindings,
  the formatted text, and the runs. The programs and the calls of the runtime's tests were taken from a trace of the whole Rust test run, so
  each call has its arguments, answers and limits. Those with the runtime's own API also run with a collection at every safe point and a
  budget of 7 steps.
- a `*_tests.blood` file: the same assertions there.
- **elsewhere**: another part of the port, with its own tests: the command (`blood/cli`), Wasm (`blood/wasm`), the journal
  (`blood/journal`), the conformance runner (`blood/conformance`). Not judged here beyond the names of its tests.
- **Rust only**: types, traits, sizes, allocation, panics of a constructor, or a part that the port leaves out.
- **NOT covered**: said where it applies, and listed again at the end.

## Text and syntax

| File | Where |
|---|---|
| telos-core/src/source.rs | `core/core_tests.blood`. The panic of an inverted span is Rust only |
| telos-core/src/diagnostic.rs | `core/core_tests.blood`, `core/positions_tests.blood`. The two panics on a code that is not kebab-case are Rust only: codes are constants |
| telos-core/src/source_map.rs | `core/positions_tests.blood`; recorded, in every diagnostic of an imported module |
| telos-core/src/token.rs | Rust only: slots, generations and bit layout of the token table. That a token answers once, and only its own run: `embed/embed_tests.blood` |
| telos-core/tests/js_positions.rs | `core/positions_tests.blood`, with the fixture |
| telos-ir/src/artifact.rs | `ir/artifact_tests.blood` |
| telos-ir/src/fixed.rs | `ir/ir_tests.blood` |
| telos-syntax/src/lexer.rs, layout.rs, library.rs, prelude.rs | `syntax/lexer_tests.blood`, `syntax/parser_tests.blood` |
| telos-syntax/tests/corpus.rs | recorded; its fixture's trees were compared with the prototype's by Rust, and the port with Rust. The round trip of JSON strings tests the test's own reader |
| telos-syntax/tests/parser.rs | recorded; nesting and its limit: `syntax/parser_tests.blood`. NOT covered: that the deepest accepted program parses in a stack of a given size |
| telos-syntax/tests/ranges.rs | recorded; literals: `ir/ir_tests.blood`; intervals: `check/coverage_tests.blood` |

## Checker

| File | Where |
|---|---|
| telos-check/src/capture/affine.rs, value.rs | `check/capture_tests.blood` |
| telos-check/src/checker/mod.rs | `check/coverage_tests.blood` |
| telos-check/src/compile.rs | recorded (artifacts); the conversion between two copies of a type is Rust only |
| telos-check/src/requirements.rs | `check/requirements_tests.blood` |
| telos-check/src/types.rs | `check/types_tests.blood` |
| telos-check/tests/check.rs | recorded; the load gate: `check/check_tests.blood`. NOT covered: the completions the report of an *incomplete* program lists, which nothing reads (it has no artifact) |
| telos-check/tests/examples.rs, ownership.rs, ranges.rs, requirements.rs, soundness.rs | recorded: status, codes, messages and places, not only the fragments the tests look for |
| telos/src/program.rs | recorded (signatures); `embed/program_tests.blood`, "an entry lists its checked requirement row, and one that needs a host is not called" |
| telos/tests/binding_patterns.rs, conditional.rs, contextual.rs, predicate_match.rs, provisions.rs, recovery.rs | recorded; `embed/program_tests.blood` |
| telos/tests/callable_soundness.rs, generics_rows.rs, tail_calls.rs | recorded; `embed/program_tests.blood`, `embed/execution_tests.blood` |
| telos/tests/data_values.rs, declared_types.rs | recorded; `embed/values_tests.blood` |
| telos/tests/artifacts.rs | `embed/execution_tests.blood`; the pinned bytes of version 4: `golden/pinned_tests.blood` with `golden/pinned/v4.telosc` |

## Runtime

| File | Where |
|---|---|
| telos-runtime/tests/eval.rs, effects.rs, machines.rs, ranges.rs, tasks.rs, cleanup.rs, wait.rs, transfers.rs | recorded; `embed/embed_tests.blood`. Rust runs most of these programs without checking them. A program that the checker refuses is saved twice, as written, where the refusal is recorded, and with the types it needs, where its runs are. NOT covered: defects that only an unchecked program reaches, below. Rust only: the counts of live scopes and collections; that memory stays bounded is checked by runs under a limit on scopes |
| telos-runtime/tests/patterns.rs | recorded. NOT covered: the load-time checks of patterns and constructors in a program that was not checked |
| telos-runtime/tests/program_reuse.rs | recorded one after another; interleaved: `golden/pinned_tests.blood`, each pair of entries at three budgets |
| telos-runtime/tests/corpus.rs | recorded; its fixture is the same corpus with the prototype's results, which Rust was compared with |
| telos-runtime/tests/fast_path.rs, telos-cli/tests/fast_path.rs | recorded, as programs with results. Rust only: that its two engines agree. The port has one |
| telos-runtime/tests/optimizer.rs | recorded; "the optimizer saves steps" is Rust only |
| telos-runtime/src/int.rs, fixed.rs | `runtime/runtime_tests.blood`, `runtime/fixed_tests.blood`; recorded in `integers.txt` (every fixed-width function at its limits) and `by-hand/values` |
| telos-runtime/src/value.rs, patterns.rs, data.rs, views.rs, lists.rs | recorded in `by-hand/values`; deep values: `embed/embed_tests.blood`. Rust only: operands of a wrong type, a count past the address space |
| telos-runtime/src/completion.rs | recorded. Rust only: a reply that is no pair, which the checker refuses |
| telos-runtime/src/heap.rs, stack.rs, machine.rs | Rust only (sizes, segments, generations). What they protect is covered by the runs that collect at every safe point |
| telos-runtime/src/scheduler/path.rs | shown in every recorded request (`0.1.0`). Reading a path back belongs to the journal |
| telos-runtime/src/scheduler/tests.rs | `runtime/runtime_tests.blood` has three of the nineteen. Fork order, joins, fail-fast, late answers, choices, actors and mailboxes are recorded in the runs of tasks.rs, wait.rs and transfers.rs; the order in which one event wakes several tasks: `by-hand/woken-order`, `by-hand/cancel-order`. NOT covered: that a choice holding both ends of one mailbox never pairs with itself, and the list of roots |

## Modules, contracts and tools

| File | Where |
|---|---|
| telos-modules/src/std_lib.rs | recorded (`std/`), `modules/modules_tests.blood` |
| telos-modules/tests/graph.rs, link.rs | recorded; `modules/modules_tests.blood`, `modules/graph_tests.blood` (importers with their own names, order of the answers, `std/` never asked, denials) |
| telos-modules/tests/iteration_host.rs | recorded with its answers and cancellations |
| telos-contract/src/json.rs, tests/contract.rs | `contract/contract_tests.blood`, `contract/document_tests.blood`; recorded |
| telos-bindgen/src/canonical.rs, compat.rs, names.rs | `bind/bind_tests.blood` |
| telos-bindgen/tests/contracts.rs | `bind/bind_tests.blood`; recorded (bindings of every contract). NOT covered: the reader's view of the inventory contract, field by field |
| telos-bindgen/tests/output.rs | `bind/output_tests.blood`; recorded |
| telos-lsp/tests/protocol.rs | `lsp/protocol_tests.blood`, `lsp/lsp_tests.blood`. Damaged messages and random edits beyond those were compared with the Rust server before it was removed (`differences/lsp.md`) |
| telos-embed/src/value.rs, program.rs, execution.rs | `embed/embed_tests.blood`, `embed/values_tests.blood` |
| telos-cli/src/format.rs | `fmt/fmt_tests.blood`; recorded |
| telos-cli/src/bind.rs | `bind/command_tests.blood`, `bind/output_tests.blood` |
| telos-cli/src/args.rs, grants.rs, cli.rs, compile.rs, input.rs, tests/cli.rs | elsewhere: `cli/command_tests.blood` and `cli/literal_tests.blood`, which come with the one `telos` command (#97). What `check`, `inspect`, `compile`, `fmt` and `bind` print for the fixtures is recorded |

## Other pieces

| File | Where |
|---|---|
| telos-wasm/src/encode.rs, json.rs, tests/session.rs, tasks.rs, artifact.rs, protocol.rs | elsewhere: Wasm (`wasm/`). The programs and calls of the sessions are recorded here through the host API. The transcripts `artifact.jsonl` and `protocol.jsonl` must be kept with that piece |
| telos-journal/src/codec.rs, id.rs, run.rs, sha256.rs, tests/durability.rs, iteration.rs, tasks.rs, typed_recovery.rs, examples/release/tests.rs | elsewhere: `journal/*_tests.blood`. Its programs are recorded; nothing here covers a journal |
| conformance/src/check.rs, compare.rs, format.rs, loc.rs, runtime.rs, syntax.rs, tests/check.rs, cli.rs, corpus.rs, extensions.rs, host.rs, planned.rs, runner.rs, runtime.rs, spec.rs, syntax.rs | elsewhere: `conformance/*_tests.blood`. Its cases are recorded here, and `tools/conformance.py --source` judges them by their expectations. The checks of the corpus itself (index, overrides, citations) and the twelve journal programs belong to that piece |

## NOT covered

1. Defects and load errors that only unchecked programs reach. Rust's `telos_check::prepare` and `Program::load` run a program without types;
   the port loads checked programs alone, so an ill-typed operand, a reply that is no pair or an unknown constructor never gets there. An
   artifact made by hand to hold one is not tested either, beyond what the decoder refuses.
2. The completions listed for incomplete programs.
3. The stack that the deepest accepted program needs.
4. Two unit tests of the scheduler, named above.
5. The language server's comparisons with damaged messages and random edits.
6. The inventory contract read field by field.

## What else reads `crates/`

These need a new home before `crates/` goes: `test/wasm-runtime.test.ts` (telos-wasm/tests/fixtures/artifact.jsonl), `test/bind.test.ts` and
docs/host-contract.md (telos-cli/tests/fixtures), docs/telos-bind.md (telos-bindgen/tests/fixtures/inventory.outline.md), docs/artifacts.md
(the pinned artifact, now also in `golden/pinned/`), `modules/modules_tests.blood` and `tools/gen_std_sources.py` (telos-modules/src/std_lib.rs,
the source of `std/module`), and the `parity_*` and `fuzz_*` tools, whose other side is Rust.
