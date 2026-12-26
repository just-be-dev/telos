# Telos conformance corpus

Each test pairs a Telos program with JSON expectations. The runner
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
```

The runner that executes the cases is written in Blood, in
[`blood/conformance`](../blood/conformance/README.md).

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

### The runner

`telos-conformance` decodes the same files strictly and runs them on the
implementation in `blood/`:

```sh
mise run conformance                         # what `mise run check` runs: both corpora, strict
mise run conformance:cases                   # lenient: fails only on normative mismatches
mise run conformance:cases --strict          # also fails while normative items are pending
mise run conformance:cases --quiet calls/    # id prefixes, failures and summary only
mise run conformance:cases --informative     # also compare message/display/types
mise run conformance:cases --cases DIR       # another corpus directory
```

It applies the reviewed overrides in [`spec/`](spec/README.md) to the core cases
and adds the split fixtures there. `--extensions`, `--feature ID`,
`--positive`/`--negative` and `--list-features` run `extensions/` instead, by
README bullet; see `extensions/README.md`. Pending extension programs with host
checks (the durability ones) run as scenarios on the journal; `--json` prints the
extension report, scenario states included, as JSON.

Every expectation is an item with a tier: the load outcome, the checker report,
each signature and each run. Each item passes, fails with mismatches (JSON
paths) or is **pending** because the implementation
does not do it yet. Normative failures are listed per case; legacy failures are
listed apart as *legacy divergences* and never fail the run. Exit status: 0 when
the run passes, 1 for normative mismatches (or, with `--strict`, any pending
normative item or an empty selection), 2 for bad arguments or a malformed corpus.

1. **Syntax**: a lexical or syntax error is the load outcome, judged with its
   location and message.
2. **Semantics**: the spec checks a program when it loads, so:
   - **rejected**: the load fails with kind `runtime` (the kind both corpora
     use for load rejections) at the first error diagnostic, with its message;
   - **incomplete**: pending; the checker could not establish the program, so it
     is never `ok`;
   - **verified** (warnings allowed): `ok`.

Signatures list the requirement rows the checker infers; `call` refuses an entry
with requirements, and `start` one whose requirements the host does not grant. For
a suspended execution the runner uses the script's `resume` and `cancel` steps to
answer or cancel the outstanding request.

#### Results

- Core: 97 cases. All 274 items and 73 runs pass, with 53 overrides applied.
- Extensions: 268 cases. All 943 items and 532 runs pass, and so do the 33 host-check
  scenarios of the 12 pending programs.

#### Static rejection at load

Some core fixtures record a successful load followed by a failed call, because
the snapshot did not check types when it loaded a program. The spec requires that
check, so such a case is rejected before any call. Its override says where and why;
see [`spec/README.md`](spec/README.md).

### Authoring a case

Write the `.telos` file and a draft JSON holding only the inputs: `title`,
`source`, `tier`, optional `spec`/`quirk`/`note`, `check: true` to record a
checker report, `signatures: ["entry", ...]` to record entry contracts, and
`runs` without `expect`. For `start` runs, list host answers in `script` as
`{ "resume": <value> }`, `{ "cancel": true }` or
`{ "reuse": "resume" | "cancel", "answer"?: <value> }`. Then write each
`request` and `expect` from the spec. The runner shows the implementation under test, so do
not copy its output into a case without checking it against the spec. Run
`mise run conformance:format <id>` to check the format.

## Format (`telos-conformance/1`)

The single definition is `runner/fixture.ts`; `case.schema.json` is
generated from it. All variants are externally tagged (one key per object,
serde's default enum encoding).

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
informative: the runner compares them with `--informative` to catch
drift, but an implementation may ignore them. The shipped cases record only messages;
`blood/golden/expected/conformance.txt` has what this implementation shows. Legacy-tier expectations document historical
behavior; a conforming implementation may differ as their `quirk` says, but not from a case's
`check`.

## Known gaps

- No cases for features the snapshot does not implement: types and type
  aliases, capturing blocks, concurrency, durability, string interpolation, generic effects and rows beyond
  `requires`. Spec-derived acceptance cases for these live in
  `extensions/` (see `extensions/README.md`).
- Machine groups (`test/machine-groups.test.js`) and the checkers example
  are not captured yet.
- The `variant` and `opaque` value forms are defined but no case returns
  one yet. `float`, `list` and `range` are used by extension cases only.
