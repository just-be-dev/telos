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
  errors. **`loc: null` and the missing `message` mean "not pinned"**: the
  location and wording come from the implementation. When a feature
  lands, run it, review the reported location against the spec and pin
  `loc` (and a `check` report if the checker covers it). Until then, a
  runner compares only that loading fails and its `kind`.
- **Pending** files are plain Telos with a header comment stating the
  intended outcome and what is missing. They are not cases: either
  `telos-conformance/1` cannot express the host side (several outstanding
  requests, runtime cancellation, journals, limit outcomes, exit reports)
  or the spec has not decided the behaviour (interpolation, numerics,
  answer contracts). `index.json` tags each one `host-protocol` or
  `spec-decision`.

A load failure stops a program before any run, so every negative case is
its own small file rather than a run of a positive case.

## Running

```sh
node conformance/extensions/check.ts              # validate structure and index (exit 1 on problems)
node conformance/extensions/check.ts --reference  # also print whether the TS reference loads each source today
```

`check.ts` decodes every case with the `Case` schema (excess keys are
errors), checks the conventions above, that requests only target granted
capabilities, that every `.telos` has a JSON or a pending entry, and that
`index.json` lists every case and pending file exactly once, with
positive/negative matching the case's `load`. It never executes a case.

To execute cases, point a runner at `cases/` instead of `../cases/`: the
reference runner's `listCases(dir)` and `verify` accept any directory.
Expect failures on the reference; that is the point.

## Index

`index.json` has one entry per README bullet: the bullet text, its spec
sections, and the ids of positive cases, negative cases and pending files
(with `needs` and a one-line `gap`). `provisional` holds the text of the
audit decisions the cases cite.

| bullet | positive | negative | pending |
|---|---:|---:|---:|
| load-time checking | 2 | 5 | 0 |
| coverage, ownership, lifetimes, affine, heap, missing clauses | 4 | 6 | 1 |
| records, types, unions, Option, guards, `?`, `catch`, error sets | 9 | 18 | 0 |
| `return`, `break`, `continue`, loops, `boundary` | 3 | 6 | 1 |
| string interpolation | 0 | 0 | 2 |
| generics, rows, callable types, forwarding, projections, impl expressions | 7 | 9 | 0 |
| answer contracts, request descriptions | 1 | 2 | 1 |
| concurrency, cleanup, durability | 3 | 3 | 10 |
| Float, `/`, `%` | 1 | 1 | 4 |

80 cases (109 runs) and 19 pending files.

## Using a case when implementing a feature

1. Find the bullet in `index.json`; read its positive and negative cases
   and the spec sections they cite.
2. Implement until the positive runs produce the expected values and the
   negative sources are rejected at load. Run them with your runner, or
   with the reference runner pointed at `cases/`.
3. Pin what the spec left to you: `loc` (and optionally `message`, `check`)
   of the negative cases.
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

- Static rejections cannot say *which* check fired, since locations and
  diagnostic codes are not pinned. Pin them when the checker lands.
- Several cases use Proposed syntax (`describe`, `caused_by`, field update,
  `Impl<..>` types); `note` says so.
- `bracket(acquire, release, use)` stands in for the undecided cleanup
  primitive (audit P4).
- Records have no value form in `telos-conformance/1`; record cases return
  fields instead.
