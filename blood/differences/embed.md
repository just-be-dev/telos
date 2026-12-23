# Where the host API differs from Rust on purpose

- **A value holding a function or a view prints as Telos text.** Rust falls back to its own debug form for the whole value:
  `Tuple([Opaque("<closure>"), Int(Int(Small(30)))])`. Here it is `(<closure>, 30)`. Test: "a value holding a function prints as
  Telos text".
- **An operation the host does not provide always ends the run.** When the task that performs it is cancelled within the same step,
  Rust reports "This suspension token was already completed or cancelled" or goes on, depending on the budget of the step. Here
  the run ends with "Unhandled operation Net.Get: the host does not provide Net" for every budget. Test: "an ungranted operation
  ends the run even when its task is cancelled in the same step".
