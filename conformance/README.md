# Telos conformance corpus

Each test pairs a Telos program with JSON expectations. The Rust runner
loads the source, follows the runs in the JSON and compares the results.
The core fixtures preserve a snapshot from `41710c4`. Derive new expectations
from the spec.

```
conformance/
  case.schema.json      JSON Schema (2020-12) of a case, generated
  cases/<area>/<name>.telos
  cases/<area>/<name>.json
  planned/              specified, not implemented yet (planned/README.md); not run by `check`
  run.ts                structural check and schema generator (Node, Effect)
  runner/               format schema and case loading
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
mise run conformance:format                    # decode every case strictly against the format
mise run conformance:format machines/ calls/   # only ids starting with these prefixes
mise run conformance:format --schema           # regenerate case.schema.json
mise run conformance:format --spec             # the spec-mode split fixtures (spec/cases)
```

The task runs `conformance/run.ts` on Node (type stripping) and installs the
dependencies it needs. `run.ts` never runs a case: it
checks that every case decodes and that its source exists, and exits 1
otherwise.

### Rust runner

`telos-conformance` (Rust 1.90, serde) decodes the same files strictly and runs
them against the Rust crates through an adapter seam:

```sh
mise run conformance:rust                    # lenient: fails only on normative mismatches
mise run conformance:rust --strict           # also fails while normative items are pending
mise run conformance:rust --quiet calls/     # id prefixes, failures and summary only
mise run conformance:rust --informative      # also compare message/display/types
mise run conformance:rust --cases DIR        # another corpus directory
mise run conformance:rust --spec             # spec mode: reviewed overrides + split fixtures
mise run conformance:rust --both             # reference mode, then spec mode
mise run conformance                         # what `mise run check` runs: spec mode and extensions, strict
```

`--extensions`, `--feature ID`, `--positive`/`--negative` and
`--list-features` run `extensions/` instead, by README bullet; see
`extensions/README.md`.
Pending extension programs with host checks (the durability ones) run as
scenarios on `telos-journal` (`src/host.rs`, `src/durable.rs`); `--json`
prints the extension report, scenario states included, as JSON.

Every expectation is an item with a tier: the load outcome, the checker report,
each signature and each run. Each item passes, fails with mismatches (JSON
paths) or is **pending** because the implementation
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
values exactly in both directions (fixture `int` strings are unbounded). Signatures
list the requirement rows `telos-check` infers and checks; `call` refuses an
entry with requirements and `start` one whose requirements the host does not
grant. For a suspended execution the runner uses the script's `resume`
and `cancel` steps to answer or cancel the outstanding request.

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
   - **verified** (warnings allowed): `ok`. `telos-check` infers requirement
     rows and checks written `requires` bounds, so a row violation is a
     rejection at load.

`SyntaxParser::new()` alone (no semantic gate) still answers pending for every
source that parses; `tests/syntax.rs` pins the syntax gate that way.

#### Results by mode

Core, 87 cases: items normative 146 pass / 97 fail / 0 pending, legacy 6 / 29 /
0; runs normative 38 / 39 / 0, legacy 1 / 21 / 0; pending by component parser 0,
checker 0, runtime 0. The lenient run exits 1 (see below); `--informative`
adds message drift (134 / 109 / 0). Every run that fails, fails because its load
did (a static rejection), and each of the 39 failing cases has a reviewed override.

Spec mode (`--spec`), 102 cases: items normative 274 / 0 / 0, legacy 7 / 3 / 0
(allowed divergences); runs normative 73 / 0 / 0, legacy 2 / 0 / 0; pending by
component 0; 55 overrides applied. Effects, handlers and machines run, host requests
included (`TelosRuntime` answers them through one-shot tokens). `--spec --strict`
passes.

Extensions (`--extensions`), 146 cases: items normative 504 / 0 / 0; runs normative
274 / 0 / 0; 12 pending programs, whose 33 host-check scenarios all pass.
`--extensions --strict` passes.

`tests/runtime.rs` pins the façade: in both corpora no signature or run fails
in a case whose load passes, and every pending one has a known reason.

#### Static rejection at load

Some core fixtures record a successful load followed by a failed call.
The spec requires load-time checking, so the Rust implementation rejects
those programs before any call. See `tests/check.rs` for the affected cases.

- **Expected `ok`, statically rejected** (36 normative, 5 legacy cases).
  `checker/incomplete-ambiguous-operation` is one: §5 ("Inference and
  interfaces" 3) reports a genuinely ambiguous constraint at its source, where
  the fixture records it as incomplete. 31
  normative `checker/*` and `effects/handlers`/`failures/intrinsic-errors` cases
  carry an opt-in `check` report that rejects them; their `load: "ok"` records
  a load without type checking. `calls/direct-calls`, `calls/pipes` and `machines/instances`
  have no `check` but keep ill-typed functions next to well-typed ones
  (`wrong_arity`, `overfull`, `private_state`, run as legacy runs); the whole
  file is rejected, so their normative runs fail as blocked by the load.
  `checker/unused-result-warning`
  is rejected because §8.2 makes a discarded `Result` an error (the fixture
  records a warning). The 5 legacy cases are the runtime defects the spec rejects statically,
  as their `quirk` says.
- **Load-time rejections**: 21 of 22 pass at the recorded location;
  `patterns/mixed-pattern-kinds` is located at the arm (4:9), the fixture at the
  `match` (2:5). `effects/row-violation` is rejected at the recorded location.
- **Check reports** (5 fail), all differences from the frozen expectations:
  `checker/missing-ok` verifies (§8.3.2 inserts the `Ok`),
  `checker/unused-result-warning` rejects (§8.2),
  `checker/incomplete-ambiguous-operation` rejects (§5, above),
  `checker/incomplete-failing-setup` verifies (§6.1.8, §6.2, §6.5: a setup
  failure goes to the installer, which is checked) and
  `failures/intrinsic-errors` drops its `incomplete` report (§8.3.3: a generic
  payload's completion is decided at its definition).
- **Incomplete checks**: no core case is left `incomplete`; `tests/check.rs`
  keeps the pending path covered with a receiver whose effect a later function
  of its group decides.
- **Extensions**: every negative case that parses pins the `check` report
  `telos-check` gives it (codes and locations normative), so none passes
  for an unrelated reason; `errors/fail-call` is rejected because `fail` is
  not a name (§8: errors are raised bare).

Columns: report byte spans only. `Diagnostic::render` and
`Diagnostic::js_location` count UTF-16 units, one more
per character outside the BMP earlier on the line than the fixture's
scalar-value column; `src/syntax.rs` pins this with a test.

To plug in an implementation, implement the traits in `src/adapter.rs` and pass
them to `cli::main` (in `src/main.rs`, or in a bin or test of your own crate):

- `Parser::load(&Source) -> Step<Result<Program, Failed>>`;
- `Checker::check(&Source) -> Step<CheckReport>`;
- `Runtime<Program>`: `signature`, `call`, `start`, `resume`, `cancel`. Each
  defaults to pending (`Err(Pending)`) unless the adapter implements it.
- optionally `host::HostAdapter` (pass it to `cli::main_with_host`): runs the
  host checks of pending extension programs and says which `host::Hook`s it
  provides; `cli::main` uses `NoHost`, which leaves every scenario pending.

Values cross the seam in fixture form (`format::Value`, `format::Request`).
Locations cross as byte `Span`s into the `Source` the runner passed; the runner
converts them to fixture locations in `src/loc.rs`, the one place that counts
columns. `telos_core::Position` has no scalar column: its `utf16_column` and `utf8_column` differ from the fixture column as
soon as a non-ASCII character precedes the location on its line. Today no
corpus location has one, so the corpus alone cannot catch a wrong unit; the
Rust tests pin the conversion with synthetic sources.

#### Spec mode (`--spec`, `--both`)

The differences above that are the spec's, not `telos-check`'s (load-time
typing, §8.3.2 completion, §8.2 discarded results), are recorded as reviewed,
cited overrides in `spec/overrides.json`, and the five mixed cases are split
into well-typed and ill-typed fixtures under `spec/cases`. `--spec` judges the
Rust runner against those; the case files stay as captured, and reference mode
(judging against the recorded expectations) ignores them. Spec mode leaves 22 normative failures, all `telos-check`
discrepancies. See [`spec/README.md`](spec/README.md).

### Authoring a case

Write the `.telos` file and a draft JSON holding only the inputs: `title`,
`source`, `tier`, optional `spec`/`quirk`/`note`, `check: true` to record a
checker report, `signatures: ["entry", ...]` to record entry contracts, and
`runs` without `expect`. For `start` runs, list host answers in `script` as
`{ "resume": <value> }`, `{ "cancel": true }` or
`{ "reuse": "resume" | "cancel", "answer"?: <value> }`. Then write each
`request` and `expect` from the spec. The Rust runner is the implementation under test, so do
not copy its output into a case without checking it against the spec. Run
`mise run conformance:format <id>` to check the format.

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
| `modules` | optional module graph (§11.5): `{ "counters/local": "name/counters/local.telos" }`, logical import path to Telos file, relative to the JSON file; `source` is the entry module |
| `tier` | `normative` (the spec requires this outcome) or `legacy` (recorded behavior, see `quirk`) |
| `spec` | spec sections or acceptance rows backing it (`§6.5`, `12.27`) |
| `quirk` | for legacy: how a conforming implementation should differ |
| `note` | anything else (e.g. "§6.5 is Proposed") |
| `load` | `"ok"` or `{ "failure": Failure }`: parsing and building declarations |
| `check` | optional static checker report (see below) |
| `signatures` | optional `{ entry: { params, requirements } }` |
| `runs` | executions, in order, against the one loaded program; each run is an independent call or execution (no state carries over) |

A run may override `tier`, `spec`, `quirk` and `note`; otherwise it
inherits the case's.

### Module graphs

A case with `modules` is a static module graph: the runner is the host
(§11.5) and resolves an import to exactly the files the case lists, or to
the built-in `std/...` modules; nothing else is read while linking, and an
unlisted path is an unresolved module. A path is `/`-separated lowercase
identifiers and never `main` (the entry's name). The graph is linked before
checking and runs in one span space with the entry first, so locations in
`load`, `check` and run failures are entry locations; a diagnostic in
another module has `loc: null`. `"modules": {}` links the entry alone (built-in
modules only). Link errors of the graph (unresolved module, import cycle)
fail the load as `runtime`, like other static rejections; only a parse error
is `syntax`.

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
| `{ "float": "0.5" }` | `Float`, a finite binary64 as decimal text (`-?(0\|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`, nearest value); compared by value, so `"0.5"` equals `"5e-1"` and `"-0.0"` differs from `"0.0"`. Provisional: P9 |
| `{ "bool": true }` | `Bool` |
| `{ "string": "héllo" }` | `String` |
| `"unit"` | `()` |
| `{ "tuple": [v, ...] }` | tuple |
| `{ "list": [v, ...] }` | `List<T>`, items in order. Provisional: P6 |
| `{ "range": { "first": "-5", "last": "3" } }` | `Range` (§2.3.7): both bounds included, exact, as `int` text; empty when `first > last` |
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
snapshot was an opt-in tool, so `check` on a `legacy`
case shows the static rejection a conforming implementation gives instead
of the recorded runtime failure.

### What is normative

Compare `kind`, `loc`, values, requests, outcomes, signatures, and
diagnostic `code`/`severity`/`loc`. `message`, `display` and `types` are
informative: the Rust runner compares them with `--informative` to catch
drift, but an implementation may ignore them. Legacy-tier expectations document historical
behavior; a conforming implementation may differ as their `quirk` says.

## Known gaps

- No cases for features the snapshot does not implement: types and type
  aliases (`type` is rejected; recorded as legacy), capturing blocks, concurrency,
  durability, string interpolation, generic effects and rows beyond
  `requires`. Spec-derived acceptance cases for these live in
  `extensions/` (see `extensions/README.md`).
- Machine groups (`test/machine-groups.test.js`) and the checkers example
  are not captured yet.
- The `variant` and `opaque` value forms are defined but no case returns
  one yet. `float`, `list` and `range` are used by extension cases only.
