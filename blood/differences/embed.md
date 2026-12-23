# Where the host API differs from Rust on purpose

- **A value holding a function or a view prints as Telos text.** Rust falls back to its own debug form for the whole value:
  `Tuple([Opaque("<closure>"), Int(Int(Small(30)))])`. Here it is `(<closure>, 30)`. Test: "a value holding a function prints as
  Telos text".
