# How the journal's examples meet trouble

**The order worker** (`cli/recover.blood`)

- **A ledger that cannot be read is no answer about a charge.** The worker that reconciles a lost charge stops before the dispatch, with the
  error. It would charge twice if it took the ledger for an empty one. A missing ledger means that the provider never saw the charge.
  Test (`journal/recover_tests.blood`): "a ledger that cannot be read is not taken for an empty one".
- **A ledger that cannot be written is an error.** The exit status is 1.

**The release worker** (`cli/release.blood`)

- **`TELOS_BUILD_ID` is read when the worker starts.** Set it to the same value for every worker of a run: a run started under another build is
  refused.
- A `DIR` below a file is a missing journal, and a deadline in `timer` that is no number a "missing or invalid timer record".
