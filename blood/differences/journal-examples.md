# Where the journal's examples differ from Rust on purpose

`cli/recover.blood` and `cli/release.blood` against `examples/recover.rs` and `examples/release.rs` of the Rust crate telos-journal.

That crate is gone. Before it went, four scripts (`tools/parity_journal*.py` at 6106400) compared the two over random runs, damaged
journals and killed workers, each side continuing what the other wrote. What this file and the other `journal-*.md` list is all that
differed.

**The order worker**

- **A ledger that cannot be read is no answer about a charge**. Rust takes a ledger that is not UTF-8, or that it may not read, for
  an empty one. So the worker that reconciles a lost charge finds nothing, dispatches it again and writes a new ledger over the old. Here the
  worker stops before the dispatch, with the error. A missing ledger still means that the provider never saw the charge.
  Test (`journal/recover_tests.blood`): "a ledger that cannot be read is not taken for an empty one".
- **A ledger that cannot be written is an error, not a panic**. The exit status is 1, where Rust's is 101.

**The release worker**

- **`TELOS_BUILD_ID` is read when the worker starts**, because Blood has no `option_env!`. Rust reads it when the example is compiled. Set it to the
  same value for every worker of a run: a run started under another build is refused, as in Rust.

**Texts**

- Rust prints the debug form of an operating system error, or only its text. Here the line names the file: `cannot make DIR: File exists`.
- A `DIR` below a file is a missing journal here, and "Not a directory" in Rust.
- A deadline in `timer` that is no number is a "missing or invalid timer record" here, and a `ParseIntError` in Rust.
