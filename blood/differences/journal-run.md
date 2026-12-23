# Where durable runs differ from Rust on purpose

Tests are in `journal/run_tests.blood` unless another file is named. `tools/parity_journal.py` checks each difference by name.
A journal that either side wrote is unaffected, except where an entry says so.

**Damaged histories.** Rust accepts these; here they stop with a divergence at the record named.

- **A dispatch marker whose attempt does not follow the last one.** Rust takes any number, so a repeated marker counts as an
  attempt, attempt 0 is reported as "maybe delivered 0 times", and after attempt 2^64-1 the next `begin_dispatch` overflows.
  Test: "a dispatch must follow the last attempt".
- **A request whose arguments are not those of its digest.** Rust compares the digest only and ignores the recorded arguments.
  Here every record a run reproduces must be equal byte for byte. Test: "a request record's arguments must be those its digest
  covers".
- **A finished journal with a record it cannot hold.** `recover` gives the outcome of a journal that ends with one without
  executing the run, and Rust looks at no other record. Here a second header, a record of another run, or anything after the first
  outcome is a divergence. Test: "a finished journal holds one header, one outcome and records of its run".
- **A recorded value where the run returns a function.** Rust reports that the function has no durable form; here it is a
  divergence, as any other outcome in that place is on both sides. Test: "a result with no durable form is refused, or diverges from
  any history".

**Runs.**

- **An empty batch.** `answer_together` with no answers commits an empty `Together` record in Rust, and on a run that has ended it fails
  as poisoned. Here it does nothing and gives the status. An empty batch in a journal Rust wrote replays. Test: "an empty batch does
  nothing, before and after the end".
- **A run that ended has nothing pending.** When the runtime ends a run with an internal error while tasks wait, Rust's run keeps
  listing their operations and refuses answers to them as poisoned. Here they are not pending, so an answer is stale. Test: "a run
  that ended has nothing pending".
- **Several operations in one step whose effects the host did not grant.** Rust refuses the first and hands the others to the
  journal, which fails with "has no durable binding", so the run can never end. In `embed` the first one ends the run and none is
  handed out; the outcome is committed. Such a run is possible because the checker's inferred row leaves out what a function under
  `Effect<Wait>.Map` asks for. Test: "several operations the host does not serve end the run".

**Texts.** Where Rust prints the debug form of a call error, a diverging outcome or an answer, the text here is its message or the
value as Telos prints it.
