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
  pending/<area>/<name>.telos  programs whose outcome needs a host protocol
```

## Format

Cases use the core corpus format unchanged (`telos-conformance/1`, see
`../README.md`; schema `../case.schema.json`), so one runner reads both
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
  intended outcome and what is missing. They are not cases, because
  `telos-conformance/1` cannot express the host side (several outstanding
  requests, runtime cancellation, journals, limit outcomes, exit reports).

A load failure stops a program before any run, so every negative case is
its own small file rather than a run of a positive case.

## Running

The [runner](../README.md#the-runner) runs them by feature (the `id` of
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
features' pending files with what is missing. Pending files never pass as
cases: under `--strict` a selection that has any fails, like pending
normative items, unless every host check of the program passes (see Host
checks). An expected load failure with `loc: null` accepts any location but
still compares `kind`, so a parse error does not pass for a semantic
rejection; `--cases DIR` names another extension root.

Validation also checks the conventions above, that every `.telos` file belongs to a
case or a pending entry, and that `index.json` lists every case and pending file
exactly once, with positive/negative matching the case's `load`.

To try cases for behavior that Telos does not have yet, keep them in a folder of the
same layout and name it with `--cases DIR --extensions`. Move them here when they pass.

To execute cases, use the runner (`--extensions`, above), or point another
runner at `cases/` instead of `../cases/`.

## Host checks

Some pending programs have **host checks**
([`blood/conformance/host.blood`](../../blood/conformance/host.blood)): the
expectations of their header comment as named scenarios, run against the
program's source by the implementation's host adapter. The runner's adapter is
`JournalHost` (`blood/conformance/durable*.blood`): the journal in
`blood/journal`, with worker loss simulated by dropping a run and recovering from
its store, and collection forced at every safe point. Cancellation runs cleanup as
ordinary work: a cancel gives the next state, a request issued by a release, or
cancelled. A cancel while a release waits leaves that request pending under the same
token. A frame or heap limit ends a run as a defect (`frame-limit` or `heap-limit`,
journaled) after its open scopes released, like any other defect. `catalogue()` in
`host.blood` says what each scenario expects, and `--json` prints it.

Each scenario is `pass`, `fail` (an expectation broke, or the source does
not load) or `pending` (the adapter does not have it). A failed scenario fails the run;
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
(`blood/syntax/library.blood`, linked by the load gate) lowers it to
`bracket` over a host effect `File` (`Open(path) -> Result<Int, FileError>`,
`ReadLine`, `ReadAll`, `Write`, `Close` by handle) and passes `use` an
`OpenFile` installation (`file.ReadLine`, `file.ReadAll`, `file.Write`). The
host grants `File` like any capability; the conformance host
(`blood/conformance/files.blood`) grants one directory and refuses every
other path. The program installs a named `ToFile` instead of §6b's inline
`impl Logger { ... }` expression.

## Index

`index.json` has one entry per README bullet: the bullet text, its spec
sections, and the ids of positive cases, negative cases and pending files
(with a one-line `gap`). `provisional` holds the text of the
decisions the cases cite. Features specified after the README's revision
follow the bullets as entries marked `added` (the commit that specified
them), with a summary in place of the bullet text.

268 cases (537 runs) and 12 pending files; `--list-features` counts them for each
feature.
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
  report; another checker may report other codes or locations, and then fails
  those items.
- Several cases use Proposed syntax (`caused_by`, `Impl<..>` types); `note`
  says so.
- Records have no value form in `telos-conformance/1`; record cases return
  fields instead.
