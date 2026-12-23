# Where the host API differs from Rust on purpose

- **A value holding a function or a view prints as Telos text.** Rust falls back to its own debug form for the whole value:
  `Tuple([Opaque("<closure>"), Int(Int(Small(30)))])`. Here it is `(<closure>, 30)`. Test: "a value holding a function prints as
  Telos text".
- **An operation the host does not provide always ends the run, and is never asked of the host.** When its task is cancelled within
  the same step, Rust reports "This suspension token was already completed or cancelled" or goes on, depending on the step's
  budget; when several tasks perform such operations in one step, Rust can suspend at one of them. Here the run ends with
  "Unhandled operation Net.Get: the host does not provide Net" for every budget. Tests: "an ungranted operation ends the run even
  when its task is cancelled in the same step", "two tasks at operations the host does not provide end the run, unasked".
