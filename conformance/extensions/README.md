# Extension acceptance cases

Acceptance cases for the features the README lists under "Not implemented"
(snapshot `41710c4`). The core corpus (`conformance/cases/`) records what
the TypeScript reference does; these cases say what a conforming
implementation must do once a feature lands. Their expectations come from
the spec (`spec/`, §2–§13) and the audit decisions P1–P6, never from an
implementation, and none of them is expected to pass on the reference.

```
conformance/extensions/
  index.json                 README bullet -> positive, negative and pending cases
  cases/<area>/<name>.telos  source
  cases/<area>/<name>.json   telos-conformance/1 expectations
  pending/<area>/<name>.telos  programs whose outcome needs a host protocol or a spec decision
  check.ts                   structural check (does not run anything)
```

## Format

Cases use the core corpus format unchanged (`telos-conformance/1`, see
`../README.md`; schema `../case.schema.json`), so a Rust runner reads both
directories with the same types. Extension cases add three conventions:

- **Positive** cases load (`"load": "ok"`) and have at least one run with an
  expected value. Every expected value follows from a spec example or rule
  named in `spec`; when a case rests on an audit decision or a Proposed
  section, `note` says which (`Provisional: audit decision P2 ...`).
- **Negative** cases are programs a conforming implementation rejects when
  it loads them: `{ "failure": { "kind": "runtime" | "syntax", "loc": null } }`
  and no runs. `kind` is `syntax` only where the spec makes the construct
  non-syntax (reserved keywords, guards on impl clauses); every other
  static rejection uses `runtime`, the kind the core corpus uses for load
  errors. The load failure keeps `loc: null` and no `message`: which
  static check fired is pinned by the case's `check` report instead, with
  the `code`, `severity` and `loc` of every diagnostic in order (normative)
  and its `message` (informative). Review each location against the spec
  before pinning it. A `syntax` rejection has no `check` report (the
  program does not parse). A case without one compares only that loading
  fails and its `kind`.
- **Pending** files are plain Telos with a header comment stating the
  intended outcome and what is missing. They are not cases: either
  `telos-conformance/1` cannot express the host side (several outstanding
  requests, runtime cancellation, journals, limit outcomes, exit reports)
  or the spec has not decided the behaviour (answer contracts). `index.json` tags each one `host-protocol` or
  `spec-decision`.

A load failure stops a program before any run, so every negative case is
its own small file rather than a run of a positive case.

## Running

```sh
node conformance/extensions/check.ts              # validate structure and index (exit 1 on problems)
node conformance/extensions/check.ts --reference  # also print whether the TS reference loads each source today
node conformance/extensions/check.ts --readme     # also compare the bullets with README.md at the index's rev
```

The Rust runner runs them against the Rust crates, by feature (the `id` of
an index entry):

```sh
cargo run -q -p telos-conformance -- --list-features                 # features, case counts, spec sections
cargo run -q -p telos-conformance -- --extensions --quiet            # every extension case
cargo run -q -p telos-conformance -- --feature control-transfers     # one bullet (repeatable)
cargo run -q -p telos-conformance -- --feature numerics --negative   # only its load rejections (or --positive)
cargo run -q -p telos-conformance -- --feature data-and-errors errors/  # plus id prefixes
cargo run -q -p telos-conformance -- --strict --feature numerics     # fail until the feature is complete
mise run conformance:extensions -- --feature control-transfers
```

With `--extensions` (implied by the other flags here) the runner validates
`index.json` against every case first (exit 2 when it disagrees), runs the
selected cases, prints a tally per feature, and lists the selected
features' pending files with what they need. Pending files never pass as
cases: under `--strict` a selection that has any fails, like pending
normative items, unless every host check of the program passes (see Host
checks). An expected load failure with `loc: null` accepts any location but
still compares `kind`, so a parse error does not pass for a semantic
rejection; `--cases DIR` names another extension root.

`check.ts` decodes every case with the `Case` schema (excess keys are
errors), checks the conventions above, that requests only target granted
capabilities, that every `.telos` has a JSON or a pending entry, and that
`index.json` lists every case and pending file exactly once, with
positive/negative matching the case's `load`. It never executes a case.

To execute cases, point a runner at `cases/` instead of `../cases/`: the
reference runner's `listCases(dir)` and `verify` accept any directory.
Expect failures on the reference; that is the point.

## Host checks

Some pending programs have **host checks** (`../src/host.rs`): the
expectations of their header comment as named scenarios, run against the
program's source by the implementation's host adapter. The Rust runner's
adapter is `JournalHost` (`../src/durable.rs`): `telos-journal` on the
checked `telos` façade, with worker loss simulated by dropping a run and
recovering from its store, and forced collection by the runtime's collection
policy (`telos::Limits { collection: Collection::EverySafePoint | Never, .. }`,
also on `DurableProgram::with_limits`). Cancellation runs cleanup as ordinary
work (`Execution::cancel` returns the next state: a request issued by a
release, or `State::Cancelled`), which provides the hooks `cleanup-requests`,
`masked-cancel` (a cancel while a release waits leaves that request pending
under the same token) and `exit-report` (`Execution::secondary_causes`).
A frame or heap limit (`telos::Limits { max_frames, max_scopes, .. }`) ends a
run as a defect (`CallError::Failed`, journaled `Outcome::Failed { code:
"frame-limit" | "heap-limit" }`) after its open scopes released, like any
other defect (hook `limit-outcome`).

| program | scenarios |
|---|---|
| `durability/replay` | `D1` in-memory = journaled; `D2` lost at the wait, no second draft, same op_id; `D3` distinct deterministic op_ids (also from one loop line); `D4` changed program / argument stop before dispatch; `D5` nested error round-trip; `command-in-doubt` a dispatched command recovers maybe-delivered under its op_id |
| `durability/worker-loss` | `no-cleanup-on-loss`; `recover-completes` (release once); `recover-cancels` (hook `cleanup-requests`: release once after the cancel) |
| `cleanup/cancel-while-suspended` | `release-after-cancel` (in memory: the release is a new request after the cancel; old token dead); `journaled` (cancel committed before the release request; lost during the release, recovered maybe-delivered; verifies) |
| `cleanup/masked-release` | `masked` (hooks `cleanup-requests`, `masked-cancel`; in memory and journaled) |
| `cleanup/release-failure` | `secondary-cause` (hook `exit-report`: primary `Err(First)`, secondary `Second`) |
| `cleanup/file-open` | hook `file-system`, real files in a temporary granted directory: `writes-and-closes` (Open, two Writes, Close once; the file holds `onetwo`); `open-fails` (`FileNotFound`, body skipped, no Close); `outside-grant` (`../` and absolute paths are `PermissionDenied`, the outside file untouched); `cancel-closes` (hook `cleanup-requests`: cancel at the first Write, Close once, cancelled, no handle open); `journaled` (same requests and result as in memory; verification does not touch the file) |
| `control/recursion-limit` | `limit-outcome` (hook `limit-outcome`: `main` ends with the `frame-limit` defect under the default and a lowered limit, not a value, `Err` or crash); `limit-releases` (`guarded`: the open scope releases once before the limit outcome, in memory and journaled with verification) |
| `concurrency/scheduling-order` | `fork-order` (hook `task-identity`: both children outstanding at once, distinct tokens); `any-answer-order`; `journaled` (both pending at once with task op_ids; answered in either order, across a lost worker; duplicates stale; verifies) |
| `concurrency/fail-fast` | `runtime-cancel` (hook `task-identity`: the sibling's request is withdrawn by the runtime and refused afterwards); `journaled` (the request and its withdrawal committed before `Err(Boom)`; a late answer is stale; verifies) |
| `concurrency/selective-waiting` | `receive-wins`, `timer-wins` (hook `task-identity`, provisional host `Wait` provider: one request per leaf in list order; the first answer wins, the other is withdrawn and refused); `ready-together` (both answers in one `Execution::complete_together`: depth-first list order wins); `journaled` (both leaves recovered without appending; one batch names the winner, then the withdrawal; verifies) |
| `durability/collection-independence` | `baseline` (default policy); `forced-collection` (hook `forced-collection`: collect at every safe point vs never, in memory and journaled, same requests, result and journal bytes, also across a worker lost under one policy and recovered under the other) |
| `ownership/heap-counter-aliases` | hook `heap-discharge` (the runtime discharges `Heap`; a host grants nothing for it): `discharged` (`main` and `counter` advertise no requirement; `call` and `start` with no capabilities return `(1, 2, 1)`; offering `Heap` as a capability is refused); `collected-and-journaled` (`(1, 2, 1)` collecting at every safe point, and journaled with no bindings: header and outcome only; verifies) |

Each scenario is `pass`, `fail` (an expectation broke, or the source does
not load) or `pending` (the
adapter lacks a hook the scenario needs). A failed scenario fails the run;
under `--strict` a selected pending program passes only when every scenario
passes, and programs without host checks still fail it. Select programs by id
prefix and scenarios as `program#scenario`:

```sh
cargo run -q -p telos-conformance -- --strict --feature concurrency-cleanup-durability durability/
cargo run -q -p telos-conformance -- --extensions durability/replay#D2
cargo run -q -p telos-conformance -- --extensions --json durability/   # machine-readable
```

`--json` prints `telos-conformance-extensions-report/1`: `verdict`, a
`state` per case and per pending program (`host_checked` says whether it has
scenarios), and `host_checks` with `program`, `scenario`, `spec`, `expect`,
`state` and `detail`.

`File.open(path, use)` is not specified; the provisional library
(`crates/telos-syntax/src/library.rs`, linked by the load gate) lowers it to
`bracket` over a host effect `File` (`Open(path) -> Result<Int, FileError>`,
`ReadLine`, `ReadAll`, `Write`, `Close` by handle) and passes `use` an
`OpenFile` installation (`file.ReadLine`, `file.ReadAll`, `file.Write`). The
host grants `File` like any capability; the conformance host
(`../src/files.rs`, `NativeFiles`) grants one directory and refuses every
other path. The program installs a named `to_file` instead of §6b's inline
`impl Logger { ... }` expression (audit B6). To add checks for another pending program (concurrency), add a
`HostCheck` to `host::catalogue()` naming the hooks each scenario needs
(`Hook::CleanupRequests`, `Hook::TaskIdentity`, `Hook::ForcedCollection`, ...);
scenarios stay `pending` until an adapter `supports` those hooks and runs
them. `host::validate` checks the catalogue against `index.json`.

## Index

`index.json` has one entry per README bullet: the bullet text, its spec
sections, and the ids of positive cases, negative cases and pending files
(with `needs` and a one-line `gap`). `provisional` holds the text of the
audit decisions the cases cite.

| feature (`--feature`) | positive | negative | pending |
|---|---:|---:|---:|
| `load-time-checking` | 2 | 5 | 0 |
| `coverage-ownership` | 4 | 6 | 1 |
| `data-and-errors` | 9 | 18 | 0 |
| `control-transfers` | 3 | 6 | 1 |
| `interpolation` | 2 | 2 | 0 |
| `generics-rows-impls` | 7 | 9 | 0 |
| `contracts-descriptions` | 2 | 5 | 0 |
| `concurrency-cleanup-durability` | 5 | 7 | 10 |
| `numerics` | 5 | 1 | 0 |

98 cases (160 runs) and 12 pending files (all need a host protocol).
`readme` names the source: the "Not implemented" section of `README.md` at
`41710c4`, whose nine bullets the entries quote verbatim.

## Using a case when implementing a feature

1. Find the bullet in `index.json`; read its positive and negative cases
   and the spec sections they cite.
2. Implement until the positive runs produce the expected values and the
   negative sources are rejected at load:
   `cargo run -q -p telos-conformance -- --feature <id>`.
3. Pin what the spec left to you: the `check` report (codes and
   locations) of the negative cases.
4. When a case turns out to contradict the spec, fix the case and say why
   in the commit; when it contradicts a provisional decision you are
   changing, update `note` and the affected expectations together.
5. When a feature is in the core corpus, move its cases to `../cases/`
   and drop them from `index.json`.

A pending file becomes a case when the host protocol or spec decision it
names exists: extend `runner/fixture.ts` (for example a `limit` outcome,
journal input, or several outstanding requests), regenerate the schema
(`node conformance/run.ts --schema`), and write the expectation from the
header comment.

## Reviewing a case

- Does each expected value follow from the cited section or example, not
  from a guess about an implementation? Values in runs must be derivable
  by reading the source and the spec.
- Does every negative case fail for exactly one reason? An unrelated
  error (a typo, an unsupported construct elsewhere) would let a wrong
  implementation pass.
- Do provisional cases say which decision they rest on, so they can be
  updated if the decision changes?
- Are host scripts complete: every request the program makes, in order,
  with its arguments and the answer?

## Known limits

- A static rejection says *which* check fired only through its `check`
  report; a checker other than `telos-check` may report other codes or
  locations, and then fails those items.
- Several cases use Proposed syntax (`describe`, `caused_by`, field update,
  `Impl<..>` types); `note` says so.
- `bracket(acquire, release, use)` stands in for the undecided cleanup
  primitive (audit P4).
- Records have no value form in `telos-conformance/1`; record cases return
  fields instead.
