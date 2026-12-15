# Telos conformance corpus

Portable behaviour cases captured from the TypeScript reference
(`src/`, snapshot `41710c4`). Each case is a Telos source file and a JSON
file of expectations. Any implementation, including the Rust rewrite, can
run the corpus without Node: read the JSON, load the source, drive the runs,
and compare.

```
conformance/
  case.schema.json      JSON Schema (2020-12) of a case, generated
  cases/<area>/<name>.telos
  cases/<area>/<name>.json
  run.ts                reference runner (Node, Effect)
  runner/               format schema, reference adapter, comparison
  Cargo.toml, src/      Rust runner (crate telos-conformance, a workspace member)
  tests/                Rust tests of the runner and the corpus
```

Areas: `calls` (direct calls, partial application, closures, pipes),
`aliases`, `patterns`, `machines` (transitions, rollback, instances, host
effects inside clauses), `failures` (intrinsic errors, propagation, runtime
defects), `effects` (handlers, resume, host boundary), `checker` (static
checker diagnostics).

## Running

```sh
node conformance/run.ts                    # verify every case against the reference
node conformance/run.ts machines/ calls/   # only ids starting with these prefixes
node conformance/run.ts --capture aliases/ # fill or rewrite expectations from the reference
node conformance/run.ts --schema           # regenerate case.schema.json
node conformance/run.ts --spec             # the spec-mode split fixtures (spec/cases), also with --capture
```

Node 24 runs the TypeScript directly (type stripping). Install the
repository's dependencies first (`npm ci`). The runner prints `ok` or
`FAIL` per case, every mismatch as a JSON path with expected and observed
values, and exits 1 on any failure. For `start` runs whose script only
resumes, the reference runner also drives the entry through the Effect
driver (`Telos.runWith`) and requires the same outcome as the token API.

### Rust runner

`telos-conformance` (Rust 1.90, serde) decodes the same files strictly and runs
them against the Rust crates through an adapter seam:

```sh
cargo run -q -p telos-conformance --                 # lenient: fails only on normative mismatches
cargo run -q -p telos-conformance -- --strict        # also fails while normative items are pending
cargo run -q -p telos-conformance -- --quiet calls/  # id prefixes, failures and summary only
cargo run -q -p telos-conformance -- --informative   # also compare message/display/types
cargo run -q -p telos-conformance -- --cases DIR     # another corpus directory
cargo run -q -p telos-conformance -- --spec          # spec mode: reviewed overrides + split fixtures
cargo run -q -p telos-conformance -- --both          # reference mode, then spec mode
mise run conformance:rust -- --strict
```

`--extensions`, `--feature ID`, `--positive`/`--negative` and
`--list-features` run `extensions/` instead, by README bullet; see
`extensions/README.md`.

Every expectation is an item with a tier: the load outcome, the checker report,
each signature and each run. Each item passes, fails with mismatches (JSON
paths, as in the reference runner) or is **pending** because the implementation
does not do it yet. Normative failures are listed per case; legacy failures are
listed apart as *legacy divergences* and never fail the run. Exit status: 0 when
the run passes, 1 for normative mismatches (or, with `--strict`, any pending
normative item or an empty selection), 2 for bad arguments or a malformed corpus.

The binary loads with the real parser and the real checker: `telos-syntax`
(`src/syntax.rs`, `SyntaxParser`) for the syntax gate, then `telos-check`
(`src/check.rs`, `CheckedLoad`) for the semantic gate. Checker reports come from
`telos-check` too (`TelosChecker`). Signatures and runs go to the `telos`
façade (`crates/telos`, `src/runtime.rs`, `TelosRuntime`): it runs the program
the checker admitted, with the checker's elaboration applied, and converts host
values exactly in both directions (fixture `int` strings are unbounded). An
entry runs only when it provably needs no capability: an entry that may perform
an effect, install a handler or use a machine is pending (`runtime: The
requirements of <entry> are not established: ...`), never run under a guess.
`start`, `resume` and `cancel` stay pending. There is no fallback to the
TypeScript reference anywhere.

1. **Syntax**: a lexical or syntax error is the load outcome, judged with its
   location and message. All 11 core cases that expect a syntax failure pass
   (8 normative, 3 legacy, also under `--informative`).
2. **Semantics**: the parsed program goes through `telos_check::admit`. The
   spec checks a program when it loads (the snapshot's missing load-time
   checking is an extension feature, `load-time-checking`), so:
   - **rejected**: the load fails with kind `runtime` (the kind both corpora
     use for load rejections) at the first error diagnostic, with its message;
   - **incomplete**: pending (`checker: semantic load: check incomplete (...)`);
     the checker could not establish the program, so it is never `ok`;
   - **verified** (warnings allowed): `ok`, except that a source with an explicit
     `requires` row stays pending (`checker: semantic load: requirement rows not
     checked`): `telos-check` does not check requirement rows yet, and the
     reference rejects row violations at load.

`SyntaxParser::new()` alone (no semantic gate) still answers pending for every
source that parses; `tests/syntax.rs` pins the syntax gate that way.

#### Counts (as of this writing; tests pin relations, not totals)

Core, 83 cases: items normative 91 pass / 107 fail / 33 pending, legacy 9 / 26 /
0; runs normative 4 / 45 / 24, legacy 1 / 21 / 0; pending by component parser 0,
checker 14, runtime 19. The lenient run exits 1 (see below); `--informative`
adds message drift (80 / 118 / 33). Check items: 58 of 68 pass. Every run
that fails, fails because its load did (a static rejection).

Spec mode (`--spec`), 96 cases: items normative 149 / 22 / 89, legacy 9 / 0 /
1; runs normative 4 / 6 / 61, legacy 1 / 0 / 1; pending by component checker
65 (53 requirement rows, 12 incomplete checks), runtime 25. The passing runs are
`patterns/match`'s pure entries; most other runnable programs write a `requires`
row and wait for the row check.

Extensions, 80 cases: loads 21 pass / 58 fail / 1 pending
(`durability/deterministic-requests`, a `requires` row); `--feature
load-time-checking` passes all 7 loads and 8 of its 9 runs (the ninth needs
requirements the façade cannot establish yet). Most failures are still syntax the
TS-parity parser rejects.

`tests/runtime.rs` pins the façade: in both corpora no signature or run fails
in a case whose load passes, and every pending one has a known reason.

#### Static rejection versus the prototype

The core corpus records the TypeScript snapshot, whose `load` does not type
check (the checker there is opt-in) and whose ill-typed functions fail only when
called. Under the spec those programs are rejected when they load, so they
differ here. None is an adapter error; they are listed in `tests/check.rs`.

- **Expected `ok`, statically rejected** (36 normative, 5 legacy cases). 31
  normative `checker/*` and `effects/handlers`/`failures/intrinsic-errors` cases
  carry an opt-in `check` report that rejects them; their `load: "ok"` describes
  the prototype. `calls/direct-calls`, `calls/pipes`, `machines/instances` and
  `aliases/pattern-aliases` have no `check` but keep ill-typed functions next to
  well-typed ones (`wrong_arity`, `overfull`, `private_state`, run as legacy
  runs); the whole file is rejected, so their normative runs fail as blocked by
  the load. `aliases/pattern-aliases` is rejected for an `unreachable` arm after
  `Err(NotFound(id) as e)`, which looks like a checker false positive (the error
  set of the generic scrutinee should stay open). `checker/unused-result-warning`
  is rejected because §8.2 makes a discarded `Result` an error (the prototype
  warns). The 5 legacy cases are the runtime defects the spec rejects statically,
  as their `quirk` says.
- **Load-time rejections**: 21 of 22 pass at the reference's location;
  `patterns/mixed-pattern-kinds` is located at the arm (4:9), the prototype at the
  `match` (2:5). `effects/row-violation` stays pending (requirement rows).
- **Check reports** (10 fail): narrower spans than the prototype
  (`error-type-position`, `if-branch-mismatch`, `return-type-mismatch`,
  `unknown-type`), different codes for machine patterns
  (`door-alternatives-bind-different-names`, `door-unknown-state`), the generic
  `raise` tail reported at another position (`failures/intrinsic-errors`),
  requirement rows (`effects/row-violation` verifies), and two spec-over-prototype
  differences: `checker/missing-ok` verifies (§8.3.2 inserts the `Ok`) and
  `checker/unused-result-warning` rejects (§8.2).
- **Extensions**: 5 negatives pass for an unrelated reason (`Task`, `boundary`
  and `fail` are not built-ins: `concurrency/child-outlives-capability`,
  `child-reads-parent-mut`, `exit-from-child`, `control/boundary-result-mismatch`,
  `errors/fail-call`); `ownership/resume-twice` loads (continuation ownership is
  not checked); `control/reserved-keyword` loads (the parser takes `while` as a
  name); `concurrency/task-scope` is rejected (`Task`).

Retiering or splitting the core cases above is corpus work, not done here.

Columns: report byte spans only. `Diagnostic::render` and
`Diagnostic::js_location` count UTF-16 units (the TypeScript `col`), one more
per character outside the BMP earlier on the line than the fixture's
scalar-value column; `src/syntax.rs` pins this with a test.

To plug in an implementation, implement the traits in `src/adapter.rs` and pass
them to `cli::main` (in `src/main.rs`, or in a bin or test of your own crate):

- `Parser::load(&Source) -> Step<Result<Program, Failed>>`;
- `Checker::check(&Source) -> Step<CheckReport>`;
- `Runtime<Program>`: `signature`, `call`, `start`, `resume`, `cancel`. Each
  defaults to pending (`Err(Pending)`), so a runtime can land one operation at
  a time.

Values cross the seam in fixture form (`format::Value`, `format::Request`).
Locations cross as byte `Span`s into the `Source` the runner passed; the runner
converts them to fixture locations in `src/loc.rs`, the one place that counts
columns. `telos_core::Position` has no scalar column: its `utf16_column` (the
TypeScript lexer's `col`) and `utf8_column` differ from the fixture column as
soon as a non-ASCII character precedes the location on its line. Today no
corpus location has one, so the corpus alone cannot catch a wrong unit; the
Rust tests pin the conversion with synthetic sources.

#### Spec mode (`--spec`, `--both`)

The differences above that are the spec's, not `telos-check`'s (load-time
typing, §8.3.2 completion, §8.2 discarded results), are recorded as reviewed,
cited overrides in `spec/overrides.json`, and the five mixed cases are split
into well-typed and ill-typed fixtures under `spec/cases`. `--spec` judges the
Rust runner against those; the case files stay as captured, and reference mode
ignores them. Spec mode leaves 22 normative failures, all `telos-check`
discrepancies. See [`spec/README.md`](spec/README.md).

### Authoring a case

Write the `.telos` file and a draft JSON holding only the inputs: `title`,
`source`, `tier`, optional `spec`/`quirk`/`note`, `check: true` to record a
checker report, `signatures: ["entry", ...]` to record entry contracts, and
`runs` without `expect`. For `start` runs, list host answers in `script` as
`{ "resume": <value> }`, `{ "cancel": true }` or
`{ "reuse": "resume" | "cancel", "answer"?: <value> }`; the capture fills in
each `request` and `expect`. Then run `--capture <id>` and review the
diff: a capture records what the reference does, so check it against the
spec before committing.

## Format (`telos-conformance/1`)

The single definition is `runner/fixture.ts`; `case.schema.json` is
generated from it. All variants are externally tagged (one key per object,
serde's default enum encoding), so a Rust runner can derive `Deserialize`.

### Case

| field | meaning |
|---|---|
| `format` | `"telos-conformance/1"` |
| `title` | what the case shows |
| `source` | Telos file, relative to the JSON file |
| `tier` | `normative` (the spec requires this outcome) or `legacy` (what the prototype does; see `quirk`) |
| `spec` | spec sections or acceptance rows backing it (`§6.5`, `12.27`) |
| `quirk` | for legacy: how a conforming implementation should differ |
| `note` | anything else (e.g. "§6.5 is Proposed") |
| `load` | `"ok"` or `{ "failure": Failure }`: parsing and building declarations |
| `check` | optional static checker report (see below) |
| `signatures` | optional `{ entry: { params, requirements } }` |
| `runs` | executions, in order, against the one loaded program; each run is an independent call or execution (no state carries over) |

A run may override `tier`, `spec`, `quirk` and `note`; otherwise it
inherits the case's.

### Run

| field | meaning |
|---|---|
| `name` | what the run shows |
| `mode` | `call`: eager synchronous call (no host capabilities). `start`: an execution the host drives |
| `entry`, `args` | entry function and argument values |
| `capabilities` | `start` only: effects the host grants |
| `script` | `start` only: the host's side of the conversation |
| `expect` | the outcome |

Script steps, in order:

- `{ "request": Request, "resume": Value }`: the execution must be
  suspended on `request`; answer it.
- `{ "request": Request, "cancel": true }`: suspended on `request`; cancel.
- `{ "reuse": "resume" | "cancel", "answer"?: Value, "expect": Failure }`:
  use the token consumed by the previous step again; it must fail with
  `expect` (tokens are one-shot).

After the script, the run's `expect` is checked. An `Outcome` is one of:

- `{ "value": Value, "display"?: string }`: completed with a value;
- `{ "failure": Failure }`: a Telos failure (a host error in a script step
  also ends the run here);
- `{ "cancelled": true }`;
- `{ "pending": Request }`: the script ended while the execution still waits.

`Request` is `{ "effect", "op", "args": [Value] }`.

### Values

| JSON | Telos |
|---|---|
| `{ "int": "-12" }` | `Int`, exact, as decimal text (never a float) |
| `{ "bool": true }` | `Bool` |
| `{ "string": "héllo" }` | `String` |
| `"unit"` | `()` |
| `{ "tuple": [v, ...] }` | tuple |
| `{ "ok": v }` / `{ "err": v }` | `Ok(v)` / `Err(v)` |
| `{ "error": { "name": "NotFound", "fields": [v] } }` | an error value |
| `{ "variant": { "family", "tag", "fields" } }` | a constructor of a sum type or machine state |
| `{ "opaque": "<fn f>" }` | functions, handlers, operations: compared by kind text only |

### Failures and locations

`Failure` is `{ "kind": "syntax" | "runtime" | "host", "loc": Loc | null,
"message"?: string }`. `Loc` is `{ "line", "col" }`, both 1-based; **the
column counts Unicode scalar values**, not UTF-16 units or bytes. `host`
failures come from the embedding API (missing capability, wrong answer
type, reused token) and have no location.

### Checker reports

`check` is `{ "status": "verified" | "incomplete" | "rejected",
"diagnostics": [{ "code", "severity", "loc", "message"? }] }`. `code`,
`severity` and `loc` are normative for checker cases. Sources that do not
parse have no `check`. The checker in this
snapshot is an opt-in tool (`telos-js/check`), so `check` on a `legacy`
case shows the static rejection a conforming implementation gives instead
of the recorded runtime failure.

### What is normative

Compare `kind`, `loc`, values, requests, outcomes, signatures, and
diagnostic `code`/`severity`/`loc`. `message`, `display` and `types` are
informative: the reference runner compares them to catch drift, but another
implementation should ignore them. Legacy-tier expectations document the
prototype; a conforming implementation may differ as their `quirk` says.

## Known gaps

- No cases for features the snapshot does not implement: types and type
  aliases (`type` is rejected; recorded as legacy), `catch`, concurrency,
  durability, string interpolation, generic effects and rows beyond
  `requires`. Spec-derived acceptance cases for these live in
  `extensions/` (see `extensions/README.md`); `run.ts` does not run them.
- Machine groups (`test/machine-groups.test.js`) and the checkers example
  are not captured yet.
- The `variant` and `opaque` value forms are defined but no case returns
  one yet.
