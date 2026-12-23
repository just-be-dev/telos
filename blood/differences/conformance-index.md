# Spec mode, the extension index and the host checks: where Blood differs from Rust

`conformance/{spec,extensions,host}`. Everything else `tools/parity_conformance_index.py` compares is the same, byte for
byte.

## Bugs of the Rust validation, fixed

`validate` in `spec.rs` promises that an override cannot mask a discrepancy. Five kinds get past it, because it takes a
missing part for a match. Blood reports each with the message Rust already has for that rule (tests "an override cannot pass
by leaving out what its basis is about" and "the overrides of a case add up, and a citation counts once"). The shipped
overrides break none of them.

1. **`static-ownership` without a `load` or a `check`**, or on a case that records no check. `static_ownership_core` and
   `static_ownership_split` leave with `?` and report nothing, so such an override can reject any core case anywhere, with no
   reference report behind it.
2. **`discarded-result` on a case without a warning**: a `rejected` check with no error, and no failing load, equals the
   warning that is not there.
3. **`ambiguity` without a failing load**, when the ambiguity report has no location.
4. **`completion` of a case the reference does not load.** The rule says "with the load left ok" and looks only at the override.
5. **A `load` that differs from the case's in its message only** changes nothing, since messages are informative, but is not
   called a no-op. The check of an override is compared without messages, and now the load is too.
6. Not a mask: a citation written twice in one override is printed twice in the ledger. `apply` drops only what an earlier
   override of the case cited.

## Differences by design

- **A scenario that traps ends the process.** Rust turns a panic of a host scenario into a failed one (`catch_unwind`); Blood
  cannot catch a trap, so a scenario has to return `Observed.fail_with`. The Rust test of that behaviour has no counterpart.
- The host's side is the service `HostChecks` with the layer `HostChecks.None`, for Rust's trait `HostAdapter` and `NoHost`.
- `SpecCorpus.run` is not here. `SpecCorpus.overridden` answers, for a list of case ids and subjects, which expectations an
  override supplies; a runner makes those items normative and then totals them.
- `validate_checks` and `unlisted_checks` take the catalogue, so that their messages about a bad catalogue can be tested.
- A file refused for its shape gets the reasons of `conformance/format.blood`, and serde's two other spellings are refused
  (`conformance.md`). A part that may be absent (`load`, `check`, `runs`, `added`) may be `null`, as in Rust.
- `default_spec_dir` and `default_extensions_dir` are looked for beside `conformance/cases`, from the working directory upwards.

## Rules that are loose in both

A `discarded-result` override may leave out the reference's other reports, `completion` may answer any rejecting check, and
`rejected-at-load` does not ask that a displaced run failed in the reference. The ledger names the normative runs the last one supersedes.

## Checks

    blood build telos.conformance_index.main -o out/conformance_index
    (cd tools/reference/conformance-ref && cargo build --release)
    python3 -I tools/parity_conformance_index.py [--mutants N] [--seed S] [--rules]
