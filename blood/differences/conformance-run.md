# Running conformance cases: where Blood differs from Rust

Loading, checking and running a case, the verdicts and the text report (`conformance/{load,runtime,runner,report}`), against
conformance/src/{check,syntax,modules,runtime,runner}.rs and the rendering of cli.rs. Items, mismatches with their JSON paths and
reports are the same, byte for byte (`tools/parity_conformance_run.py`), but for what follows.

## Bug of the Rust runner, fixed

1. **A program that uses `File.open` has two verdicts.** The load links the library (§6.2) before it checks; `TelosChecker` does not, so the
   program loads and its `check` item says `rejected`: `Unknown type OpenFile`, `Unknown name File`. Here both items come from one check of the linked program
   (test "a program that uses File.open is checked with the library it is loaded with"). No shipped case has such a program.

## Not there yet

- **Sized integers** (`Int8` to `UInt64`, Rust commit `1d77ff5`) are missing in `check/` and `runtime/`, so the 22 cases of
  `extensions/cases/integers` differ: most stop at `Unknown type UInt8` or the like. In informative mode `interpolation/not-displayable`
  differs too, by the message "only Int, Float, ..." that now reads "only integers, Float, ...". They fail, as opposed to being
  pending, because the checker cannot tell a type it lacks from one that does not exist. `is_unported` in runner_tests.blood
  and `gap` in the script leave them out: remove both when the types arrive.

## From other parts

- The informative `display` of a value that holds a function or view: `differences/embed.md`.

## Differences by design

- No adapters: Rust's `Implementation` with `NoParser`, `NoChecker` and `NoRuntime` let the runner work before the crates existed.
- A case is parsed and checked once; the load and the check item read the same report. Rust does it once for each.
- A run owns its execution, where Rust's runtime keeps every execution it started, so "This token was not issued by this runtime"
  cannot come up.
- Rust's runner tests answer from the case itself (an oracle). Here they edit shipped cases that pass and run them for real, so a token
  that can be used twice is shown with an answer the runtime refuses, which leaves the token usable.
