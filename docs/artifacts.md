# Checked artifacts

A checked artifact is a Telos program after the checker accepted it, written as bytes.
A host that loads an artifact runs the program without the parser or the checker: it
links only [`telos-embed`](../crates/telos-embed), `telos-runtime`, `telos-ir` and
`telos-core`.

```text
telos compile app.telos            ->  app.telosc     (parser + checker + runtime load)
telos_embed::Program::load(bytes)  ->  Program        (runtime only)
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

In Rust, `telos::compile(&source)` (or `telos::Compiled::from_parsed` for a host
that parses on its own) returns the bytes and the checker's report.

Compilation is deterministic: the same program and the same compiler give the same
bytes.

## Running

```sh
telos run target/ranges.telosc                         # detected by its magic bytes
mise run example:artifact                              # compile, run, and run from a runtime-only host
```

```rust
use telos_embed::{HostValue, Program};

let bytes = std::fs::read("target/ranges.telosc")?;
let program = Program::load(&bytes)?;
let n = program.call("first_square_over", &[HostValue::int(50)])?;
```

`telos_embed::Program` is the host API that `telos::Program` uses after a source
load (`telos::Program` derefs to it). The two share one implementation of
signatures, `call`, `start`, executions, one-shot tokens, `HostValue` conversions,
argument and answer checks against the declared types, and capability checks. The
conformance corpus runs both ways (`mise run conformance:artifacts`) with identical
results.

An artifact has no source text, so runtime diagnostics carry spans but cannot be
located. `telos run` prints them as `FILE: error[code]: message`. Keep the source
if you want located messages.

## Running in JavaScript: the runtime-only Wasm module

`mise run build:wasm:runtime` builds `target/wasm/telos-runtime.wasm`: `telos-wasm`
without its default `compiler` feature, so the parser, checker, module loader and
standard library sources are not linked. It loads artifacts and runs them, nothing
else: `load_artifact`, `signature`, `call`, `start`, `step`, `complete`, `cancel`
and the `values` and `stats` helpers. Execution, host effects, grants, limits and
value checks are the same code as the full module (`crates/telos-wasm/src/session.rs`);
only source loading (`session/compile.rs`) is left out. The full module loads
artifacts too.

```ts
import * as Effect from "effect/Effect";
import * as Telos from "telos-js/wasm/effect";
import { loadTelosRuntimeWasm } from "telos-js/wasm/node";

const answer = Effect.gen(function* () {
  const program = yield* Telos.loadArtifact(bytes); // scoped, like load(source)
  return yield* Telos.run(program, "ticket_review", ["ship it"], {
    Approval: { Wait: (text) => Effect.succeed(true) },
  });
}).pipe(Effect.scoped, Effect.provide(Telos.layer(loadTelosRuntimeWasm())));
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

**Size** (`mise run wasm:size`, same revision, rustc 1.90.0, `wasm-release` profile;
the task fails if the runtime-only module is over 500 KiB compressed):

| Module                           | Raw        | gzip -9   | brotli -11 |
| -------------------------------- | ---------- | --------- | ---------- |
| `telos.wasm` (full)              | 3393.7 KiB | 986.0 KiB | 699.7 KiB  |
| `telos-runtime.wasm` (artifacts) | 1185.3 KiB | 375.6 KiB | 288.8 KiB  |

**Cost** (`mise run wasm:bench`: medians on one machine, Node 24, Apple
silicon; a sample, not a benchmark). Loading an artifact skips parsing and checking,
so it is about 7 to 9 times cheaper than loading the source; calls run the same
runtime and cost the same. `WebAssembly.Module` compile and instantiation of the
runtime-only module are about a third of the full one's.

| Program                          | Full, source | Full, artifact | Runtime-only, artifact |
| -------------------------------- | ------------ | -------------- | ---------------------- |
| `approval` load                  | 1404 µs      | 152 µs         | 185 µs                 |
| `approval` `main()` call         | 17.5 µs      | 16.2 µs        | 16.9 µs                |
| `ranges` load                    | 1534 µs      | 195 µs         | 205 µs                 |
| `ranges` `first_square_over(50)` | 11.9 µs      | 11.4 µs        | 12.5 µs                |

**Stack.** The decoder refuses nesting deeper than 1024 (`Limits::max_depth`), so
the stack an artifact needs is bounded. The module keeps Rust's default 1 MiB Wasm
stack. The deepest artifacts the decoder accepts (about 1020 nested negations,
tuples, lists or binary operators; 340 nested blocks) load, run and drop in the
runtime-only module with 768 KiB; at 512 KiB they trap. A trap discards the
instance (`TelosWasmTrap`). Native hosts need the same order of stack in release
builds; unoptimized debug builds need much more (the Rust parity test runs on a
64 MiB thread).

**Parity.** `crates/telos-wasm/tests/artifact.rs` records the artifact transcript
(`tests/fixtures/artifact.jsonl`: approval, ATM, values and limits, grants,
refused and deepest artifacts) from the native runtime-only build, checks the
default build answers the same and that each artifact answers as its source does.
`test/wasm-runtime.test.ts` replays it against both Wasm modules byte for byte and
tests the JS and Effect APIs.

## Format and versioning

```text
0..8    magic  89 54 45 4C 4F 53 0D 0A  ("\x89TELOS\r\n")
8..12   format version, u32 LE           (currently 4)
12..16  payload length, u32 LE
16..24  FNV-1a 64 of the payload, u64 LE
24..    payload: the elaborated tree, the checker's completion insertions,
        its row decisions and fixed-width integer types, and each function's requirement row
```

The full layout is documented in `telos_ir::artifact`. `artifact::version(bytes)`
reads the version without decoding.

- A runtime reads exactly one format version, `telos_ir::artifact::FORMAT_VERSION`.
  It refuses every other version with "artifact format version N is not supported
  ... recompile it from source". There is no cross-version compatibility: rebuild
  artifacts from source with the compiler that matches the runtime that will run
  them.
- The version changes whenever the bytes of some checked program would change
  meaning. That covers a field or variant added to, removed from or reordered in
  the tree or a decision, and the runtime starting to read a decision differently.
- Version 2 adds Unit discard and changes a branch without a fallback to construct an option. Recompile version 1 artifacts from source.
- Version 4 adds the fixed-width integer types of operators and patterns (spec §2.3.9). Recompile older artifacts from source. It is pinned by `crates/telos/tests/fixtures/v4.telosc`. The committed
  artifact must decode, re-encode byte for byte, run, and equal what the current
  compiler writes for `v4.telos`. When the checker's elaboration of that fixture
  changes but the format does not, regenerate it with
  `TELOS_BLESS=1 cargo test -p telos --test artifacts`. When the format changes,
  bump `FORMAT_VERSION` and pin the new version.

## Trust

An artifact is **trusted input**. The runtime does not re-run the checker. It
applies the §8.3.2 completions, the row decisions and each entry's requirement row
exactly as recorded. A forged artifact can therefore make the runtime run a program
the checker would have rejected, or advertise a weaker requirement row than the
body performs. Load only artifacts you compiled yourself, or authenticated
(signature or MAC) before calling `Program::load`. The FNV checksum only detects
accidental damage. It is not a defence against tampering.

These properties do not depend on the artifact being honest:

- **Capabilities.** A host grants effects to `start`. An operation of an effect
  that was not granted ends the execution with `CallError::Host` when it reaches
  the host. It never reaches host code.
- **Host values.** Every argument and every answer is checked against the declared
  types, as for a program loaded from source.
- **Resources.** The runtime's frame and heap `Limits` and the host's step budgets
  apply as usual.
- **Decoding.** Decoding is bounded and never panics on any input (tests cover
  every truncation and every single-byte change). The bounds are:
  `artifact::Limits::max_bytes` for the total size (default 64 MiB),
  `artifact::Limits::max_depth` for the nesting depth of expressions, blocks,
  statements, patterns and types (default 1024, checked before recursing), and
  lengths that can never claim more elements than there are bytes left. Every tag,
  boolean, span, string and integer is validated. Use `Program::load_with` for
  tighter limits.
- **Runtime load checks.** The runtime still refuses what it cannot load, such as
  duplicate declarations or unsupported constructs (`LoadError::Runtime` or
  `LoadError::Unsupported`).

An unchecked program, one built with `telos_check::prepare` and
`Completion::Inferred`, has no artifact. `artifact::encode` returns
`EncodeError::Unchecked`, and `telos_embed::Program::from_checked` refuses it with
`LoadError::Unchecked`. The format has no encoding for it.

## Limitations

- An artifact holds no source text, so its diagnostics have no line or column.
- There is no cross-version loading and no migration. Recompile instead.
- The runtime-only Wasm module has no `contract` (`telos bind`) or graph
  operations; use the full module or the CLI on the source for those.
- Artifacts are not signed. Authentication is the host's job.
- `telos inspect` and `telos bind` read source only. The host contract of an
  artifact is available through `Program::signature` and `Program::effects`.
