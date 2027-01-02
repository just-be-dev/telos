# Checked artifacts

A checked artifact is a Telos program after the checker accepted it, written as bytes.
A host that loads an artifact runs the program without the parser or the checker: the
runtime-only WebAssembly module, for example, has neither.

```text
telos compile app.telos     ->  app.telosc     (parser + checker + runtime load)
telos.loadArtifact(bytes)   ->  program        (runtime only)
```

## Compiling

```sh
telos compile examples/ranges.telos                      # writes examples/ranges.telosc
telos compile --out target/ranges.telosc examples/ranges.telos
telos compile -o - app.telos > app.telosc                # to stdout
mise run telos:compile -o target/app.telosc app.telos    # the same through mise
```

`telos compile` loads FILE exactly as `telos run` does. It resolves the module
graph, runs the checker gate and loads the program into the runtime, then writes the
artifact. A program is compiled only if it would run. A rejected program exits 1, an
incomplete one exits 2 and an unsupported construct exits 69, the same statuses as
`telos run`; nothing is written in those cases. Warnings print to stderr. A module
graph compiles into one artifact, so the artifact runs without its imports or
`std/` beside it.

An artifact holds the functions and implementations that the program's own functions can
use, and no others: importing all of `std/` adds none that aren't used. The program's own functions
are those of the entry module, which are what a host can call (`docs/host-contract.md`), so all of
them stay. So does an implementation that is picked by default, because the checker writes its picks
into the program. The declarations of types, errors and effects all stay, used or not: a host gives
and grants them by name. What isn't used is still parsed, checked and loaded once by `telos compile`,
so a mistake in it is reported as before. `blood/runtime/reach.blood` finds what is used.

Compilation is deterministic: the same program and the same compiler give the same
bytes.

## Running

```sh
telos run target/ranges.telosc                         # detected by its magic bytes
mise run example:artifact                              # compile and run
```

A program from an artifact has the same entries, signatures, requests and answers as the one from
its source, with the same argument and answer checks and capability checks. The conformance
corpus runs both ways (`mise run conformance:artifacts`) with identical results.

An artifact has no source text, so runtime diagnostics carry spans but cannot be
located. `telos run` prints them as `FILE: error[code]: message`. Keep the source
if you want located messages.

## Running in JavaScript: the runtime-only Wasm module

`mise run build:wasm:runtime` builds `target/wasm/telos-runtime.wasm` (`blood/wasm/abi.blood`
alone), so the parser, checker, module loader and standard library sources are not
linked. It loads artifacts and runs them, nothing
else: `load_artifact`, `signature`, `call`, `start`, `step`, `complete`, `cancel`
and the `values` and `stats` helpers. Execution, host effects, grants, limits and
value checks are the same code as the full module (`blood/wasm/session.blood`);
only source loading (`blood/wasm/full.blood`) is left out. The full module loads
artifacts too.

```ts
import * as Effect from "effect/Effect";
import * as Telos from "telos-js/wasm/effect";
import { RUNTIME_WASM_PATH, readWasm } from "telos-js/wasm/node";

const answer = Effect.gen(function* () {
  const program = yield* Telos.loadArtifact(bytes); // scoped, like load(source)
  return yield* Telos.run(program, "ticket_review", ["ship it"], {
    Approval: { Wait: (text) => Effect.succeed(true) },
  });
}).pipe(Effect.scoped, Effect.provide(Telos.layer(readWasm(RUNTIME_WASM_PATH))));
```

`mise run example:artifact:wasm` compiles `examples/approval.telos` and runs
`examples/run-artifact.ts`, which does this and shows a damaged artifact refused.
With the synchronous adapter it is `telos.loadArtifact(bytes)`; `telos.runtimeOnly`
says which module you have, and `load`, `check` and the other source operations
throw a `TelosWasmError` naming `loadArtifact`.

A refused artifact (not an artifact, truncated, another format version, a bad
checksum, over a limit) is a `TelosWasmError` with `code: "artifact"`, kind
`runtime`, no location; in the Effect API it is a `TelosRuntimeError`. A missing
grant is a `TelosHostError`, as for source.

**Size** (`mise run wasm:size`, same revision, Blood 0.0.20, Clang and LLD 20;
the task fails if the runtime-only module is over 500 KiB compressed):

| Module                           | Raw        | gzip -9    | brotli -11 |
| -------------------------------- | ---------- | ---------- | ---------- |
| `telos.wasm` (full)              | 2815.3 KiB | 1107.0 KiB | 767.7 KiB  |
| `telos-runtime.wasm` (artifacts) | 955.5 KiB  | 377.1 KiB  | 283.6 KiB  |

**Cost** (`mise run wasm:bench`: medians on one machine, Node 22, Linux
x86-64; a sample, not a benchmark). Loading an artifact skips parsing and checking,
so it is about 10 times cheaper than loading the source; calls run the same
runtime and cost the same. `WebAssembly.Module` compilation of the
runtime-only module is about a third of the full one's.

| Program                          | Full, source | Full, artifact | Runtime-only, artifact |
| -------------------------------- | ------------ | -------------- | ---------------------- |
| `approval` load                  | 2288 µs      | 196 µs         | 238 µs                 |
| `approval` `main()` call         | 23.4 µs      | 22.0 µs        | 24.0 µs                |
| `ranges` load                    | 2822 µs      | 251 µs         | 279 µs                 |
| `ranges` `first_square_over(50)` | 16.8 µs      | 17.8 µs        | 17.7 µs                |

**Stack.** The decoder refuses nesting deeper than 1024, so
the stack an artifact needs is bounded. The deepest artifacts the decoder accepts
(about 1020 nested negations, tuples, lists or binary operators; 340 nested blocks)
need a little over 4 MiB, so the modules are linked with an 8 MiB Wasm stack (`blood/tools/wasm-ld.sh`).
Overrunning it is a trap, which discards the instance (`TelosWasmTrap`).

**Recorded answers.** `test/fixtures/wasm/artifact.jsonl` holds an artifact transcript
(approval, ATM, values and limits, grants, refused and deepest artifacts).
`test/wasm-runtime.test.ts` replays it against both Wasm modules
byte for byte and tests the JS and Effect APIs; `mise run wasm:bless` records an
intended change. It leaves the file alone and fails when an artifact that loaded is refused, which is what a new format
version does. Then put the bytes of `telos compile`, in hex, in the `request` of each `load_artifact` and bless again. In order,
the programs are `examples/approval.telos`, `examples/atm.telos`, `artifact-f2963779` in `blood/golden/programs/telos-wasm.txt`,
`fn add(a: Int, b: Int) -> Int { a + b }` without its last byte, with format version 1 and with a damaged last byte, and
`fn deep() -> Int { 1 }` with as many negations around the `1` as the decoder takes, and with one more.

## Format and versioning

```text
0..8    magic  89 54 45 4C 4F 53 0D 0A  ("\x89TELOS\r\n")
8..12   format version, u32 LE           (currently 19)
12..16  payload length, u32 LE
16..24  FNV-1a 64 of the payload, u64 LE
24..    payload: the program in the core, the names of the full-row functions, and each
        function's requirement row
```

The core (`blood/ir/tree.blood`) is the same whatever syntax a program was written in. It has no form that only says in a
shorter way what others mean. The parser builds it, and the checker, the runtime and the compiler to JavaScript all read that one
tree. In memory it also has the types that are written in functions, how each expression was written and all that it covers, for
the checker and its messages. An artifact has none of those.

What the checker decided is in the tree, at the expression that it is about (`blood/check/core.blood`): what completes a tail
(`Complete`), the fixed-width type that an operator's result has to fit (`Fit`), and the row that a call of a full-row function
passes, as its last argument (`Row`).

A name that starts with `#` is one that no program can have. The other forms are written with what is there:

| Written            | In the core                                                                                                                                                                                   |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `a && b`           | a `match` on `a`: `b` on `true` and `false` on `false`                                                                                                                                        |
| `a \|\| b`         | a `match` on `a`: `true` on `true` and `b` on `false`                                                                                                                                         |
| `a ? { b }`        | a `match` on `a`: `b` in `Some` on `true` and `#none` on `false`, or with `?? { c }` just `b` and `c`                                                                                         |
| `a ?? b`           | a `match` on `a`: `#held` on `#some(#held)` and `b` on `#none`                                                                                                                                |
| `a?`               | the same with a `return` of `#none` for `b`                                                                                                                                                   |
| `a?.b`             | a `match` on `a`: `#held.b` in `Some` on `#some(#held)` and `#none` on `#none`. A `b` that is an `Option` already is in no `Some`                                                             |
| `a!`               | a `match` on `a`: `#held` on `#ok(#held)` and `#failed` on `#err(#failed)`. The error fails as a value does                                                                                   |
| `f(a, _)`          | a block that keeps `f` and `a` in names and gives an `fn` of what is missing                                                                                                                  |
| `a caused_by b`    | a call of `#caused_by`, which gives `a`                                                                                                                                                       |
| `while a { b }`    | a `loop` whose whole body is a `match` on `a`: `b` on `true` and `break` on `false`                                                                                                           |
| `for x in a { b }` | a block that keeps `a` as `#source` and a `#state`, around a `loop` whose whole body is a `match` on the next step: `#some((x, #later))` keeps the state and does `b`, and `#none` is `break` |

A `break` and a `continue` say how many loops to pass, since one in the condition of a `while` leaves the loop around it. The
first state and the steps of a `for` come from the implementation of `Iterate` that the checker found. For a list, a range, a
`Range.by` view or the scalars of a string they're the runtime's `#iterate_start` and `#iterate_step`.

`a*` is a form of its own (`Forward`). It takes off what `Complete` put on for the function's own row, and only a run knows
what that is.

Types and the `requires` clause of a function are only there for a host. The clause is written out where a generic effect is in
it: an inferred one too, each instance once, and without aliases. So a host is told the type arguments, and its answers can be
checked against them.

The full layout is in `blood/ir/artifact.blood` and `blood/ir/artifact_nodes.blood`.

- A runtime reads exactly one format version, `ir.FORMAT_VERSION`.
  It refuses every other version with "artifact format version N is not supported
  ... recompile it from source". There is no cross-version compatibility: rebuild
  artifacts from source with the compiler that matches the runtime that will run
  them.
- The version changes whenever the bytes of some checked program would change
  meaning. That covers a field or variant added to, removed from or reordered in
  the tree or a decision, and the runtime starting to read a decision differently.
- The version is pinned by `blood/golden/pinned/v19.telosc`. The committed
  artifact must decode, re-encode byte for byte, run, and equal what the current
  compiler writes for `v19.telos` beside it (`blood/golden/pinned_tests.blood`). When the
  checker's elaboration of that program changes but the format does not, write it again with
  `telos compile`. When the format changes, bump `FORMAT_VERSION` and pin the new version.

## Trust

An artifact is **trusted input**. The runtime does not re-run the checker. It
applies the §8.3.2 completions, the row decisions and each entry's requirement row
exactly as recorded. A forged artifact can therefore make the runtime run a program
the checker would have rejected, or advertise a weaker requirement row than the
body performs. Load only artifacts you compiled yourself, or authenticated
(signature or MAC) before calling `Program.load`. The FNV checksum only detects
accidental damage. It is not a defence against tampering.

These properties do not depend on the artifact being honest:

- **Capabilities.** A host grants effects to `start`. An operation of an effect
  that was not granted ends the execution with `CallError.Host` when it reaches
  the host. It never reaches host code.
- **Host values.** Every argument and every answer is checked against the declared
  types, as for a program loaded from source.
- **Resources.** The runtime's frame and heap `Limits` and the host's step budgets
  apply as usual.
- **Decoding.** Decoding is bounded and never panics on any input (tests cover
  every truncation and every single-byte change). The bounds are:
  `ir.Limits.max_bytes` for the total size (default 64 MiB),
  `ir.Limits.max_depth` for the nesting depth of expressions, blocks,
  statements, patterns and types (default 1024, checked before recursing), and
  lengths that can never claim more elements than there are bytes left. Every tag,
  boolean, span, string and integer is validated. For tighter
  limits a native host calls `ir.decode_with(bytes, limits)` and `Program.from_checked`.
- **Runtime load checks.** The runtime still refuses what it cannot load, such as
  duplicate declarations or unsupported constructs.

A program that the checker didn't verify has no artifact. The format has no encoding for it.

## Limitations

- The runtime-only Wasm module has no `contract` (`telos bind`) or graph
  operations; use the full module or the CLI on the source for those.
- `telos inspect` and `telos bind` read source only. The host contract of an
  artifact is available through `Program.signature` and `Program.effects`.
