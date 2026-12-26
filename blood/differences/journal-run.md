# What a durable run accepts from its journal and its host

Tests are in `journal/run_tests.blood`.

**Damaged histories** stop with a divergence at the record named.

- **A dispatch marker whose attempt does not follow the last one.** Test: "a dispatch must follow the last attempt".
- **A request whose arguments are not those of its digest.** Every record a run reproduces must be equal byte for byte. Test: "a request record's
  arguments must be those its digest covers".
- **A finished journal with a record it cannot hold.** `recover` gives the outcome of a journal that ends with one without executing the run. A
  second header, a record of another run, or anything after the first outcome is a divergence. Test: "a finished journal holds one header, one
  outcome and records of its run".
- **A recorded value where the run returns a function**, as any other outcome in that place. Test: "a result with no durable form is refused, or
  diverges from any history".

**Runs.**

- **An empty batch.** `answer_together` with no answers does nothing and gives the status, also on a run that has ended. An empty batch in a journal
  replays. Test: "an empty batch does nothing, before and after the end".
- **Several operations in one step whose effects the host did not grant.** The first one ends the run and none is handed out. The outcome is
  committed. Such a run is possible because the checker's inferred row leaves out what a function under `Effect<Wait>.Map` asks for. Test:
  "several operations the host does not serve end the run".
