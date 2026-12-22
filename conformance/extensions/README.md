# Extension acceptance cases

These tests cover the features listed under "Not implemented" in the README
at `41710c4`, and features specified since (indexed lists, §5.3.1). The core
fixtures in `conformance/cases/` predate these features.

Use these cases to check a new implementation of a feature. The expected
results come from the spec (`spec/`, §2–§13) and the provisional decisions in `index.json`.

```
conformance/extensions/
  index.json                 README bullet -> positive, negative and pending cases
  cases/<area>/<name>.telos  source
  cases/<area>/<name>.json   telos-conformance/1 expectations
  cases/<area>/<name>/...    the other modules of a module-graph case (`modules`)
  pending/<area>/<name>.telos  programs whose outcome needs a host protocol or a spec decision
  check.ts                   structural check (does not run anything)
```

## Format

Cases use the core corpus format unchanged (`telos-conformance/1`, see
`../README.md`; schema `../case.schema.json`), so a Rust runner reads both
directories with the same types. Extension cases add three conventions:

- **Positive** cases load (`"load": "ok"`) and have at least one run with an
  expected value. Every expected value follows from a spec example or rule
  named in `spec`; when a case rests on a provisional decision or a Proposed
  section, `note` says which (for example, P2).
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
mise run conformance:index             # validate structure and index (exit 1 on problems)
mise run conformance:index --readme    # also compare the bullets with README.md at the index's rev
```

The Rust runner runs them against the Rust crates, by feature (the `id` of
an index entry):

```sh
mise run conformance:extensions --list-features                # features, case counts, spec sections
mise run conformance:extensions --quiet                        # every extension case
mise run conformance:extensions --feature control-transfers    # one bullet (repeatable)
mise run conformance:extensions --feature numerics --negative  # only its load rejections (or --positive)
mise run conformance:extensions --feature data-and-errors errors/  # plus id prefixes
mise run conformance:extensions --strict --feature numerics    # fail until the feature is complete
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

To execute cases, use the Rust runner (`--extensions`, below), or point another
runner at `cases/` instead of `../cases/`.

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
| `ownership/state-counter-aliases` | explicit scoped counters: `discharged` (`main` handles its requirements; `call` and `start` with no capabilities return `(1, 2, 1)`; offering an undeclared capability is refused); `collected-and-journaled` (`(1, 2, 1)` collecting at every safe point, and journaled with no bindings: header and outcome only; verifies) |

Each scenario is `pass`, `fail` (an expectation broke, or the source does
not load) or `pending` (the
adapter lacks a hook the scenario needs). A failed scenario fails the run;
under `--strict` a selected pending program passes only when every scenario
passes, and programs without host checks still fail it. Select programs by id
prefix and scenarios as `program#scenario`:

```sh
mise run conformance:extensions --strict --feature concurrency-cleanup-durability durability/
mise run conformance:extensions durability/replay#D2
mise run conformance:extensions --json durability/   # machine-readable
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
`impl Logger { ... }` expression. Each `HostCheck` in `host::catalogue()` names the hooks
its scenarios need
(`Hook::CleanupRequests`, `Hook::TaskIdentity`, `Hook::ForcedCollection`, ...);
scenarios stay `pending` until an adapter `supports` those hooks and runs
them. `host::validate` checks the catalogue against `index.json`.

## Index

`index.json` has one entry per README bullet: the bullet text, its spec
sections, and the ids of positive cases, negative cases and pending files
(with `needs` and a one-line `gap`). `provisional` holds the text of the
decisions the cases cite. Features specified after the README's revision
follow the bullets as entries marked `added` (the commit that specified
them), with a summary in place of the bullet text; `--readme` skips them.

| feature (`--feature`) | positive | negative | pending |
|---|---:|---:|---:|
| `load-time-checking` | 2 | 5 | 0 |
| `coverage-ownership` | 4 | 6 | 1 |
| `data-and-errors` | 9 | 18 | 0 |
| `control-transfers` | 3 | 6 | 1 |
| `interpolation` | 2 | 2 | 0 |
| `generics-rows-impls` | 14 | 21 | 0 |
| `contracts-descriptions` | 3 | 6 | 0 |
| `concurrency-cleanup-durability` | 5 | 7 | 10 |
| `numerics` | 6 | 1 | 0 |
| `indexed-lists` (added) | 6 | 10 | 0 |
| `modules` (added) | 6 | 13 | 0 |
| `ranges` (added) | 4 | 10 | 0 |
| `iteration-views` (added) | 2 | 5 | 0 |
| `iteration-evidence` (added) | 9 | 11 | 0 |
| `effect-declarations` (added) | 1 | 5 | 0 |
| `trailing-closures` (added) | 1 | 5 | 0 |
| `type-alternatives` (added) | 1 | 2 | 0 |
| `sized-integers` (added) | 8 | 14 | 0 |

233 cases (470 runs) and 12 pending files (all need a host protocol).
`readme` names the source: the "Not implemented" section of `README.md` at
`41710c4`, whose nine bullets the first nine entries quote verbatim.

## Reading a case

Look up the feature in `index.json` to find its cases and spec sections.
Positive runs give the expected values and the sequence of host requests
and answers. Negative cases isolate one error: the program must fail at load,
and the `check` report identifies the diagnostic and its location.

A pending file describes its expected outcome in a header comment because
the portable format cannot express it. The schema comes from
`runner/fixture.ts` (`mise run conformance:format --schema`).

## Known limits

- A static rejection says *which* check fired only through its `check`
  report; a checker other than `telos-check` may report other codes or
  locations, and then fails those items.
- Several cases use Proposed syntax (`caused_by`, field update,
  `Impl<..>` types); `note` says so.
- `bracket(acquire, release, use)` stands in for the undecided cleanup
  primitive (P4).
- Records have no value form in `telos-conformance/1`; record cases return
  fields instead.
