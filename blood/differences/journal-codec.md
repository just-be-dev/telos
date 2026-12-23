# Where the journal codec differs from Rust on purpose

The bytes are the same, and so are the byte strings refused and the reasons, but for the quoting below: `tools/parity_journal_codec.py`.

- **A tuple of fewer than two items does not encode.** Rust writes `P1;U`, which neither side reads back, so the journal could not be
  recovered. Here `encode_value` fails: `a tuple has two or more items, got 1`. Test: "a value a host built by hand is made canonical or refused".
- **Host values Rust cannot build.** `HostValue` holds record fields in a vector and an `Int` as text. Fields in any order and digits with
  leading zeros or `-0` are written in the canonical form. A record that names a field twice, and an `Int` that is not decimal digits, fail to
  encode. Same test.
- **Deep values.** Rust drops a value recursively: a journal answer nested 200,000 deep aborts a worker with an 8 MiB stack. Here it is
  read, written and dropped without recursion. Test: "deep values do not recurse".
- **`Record.describe` of an outcome is Telos text.** Rust prints its debug form, `terminal outcome Failed { kind: "defect", code: .. }`. Here it is
  `done VALUE`, `cancelled` or `failed (KIND CODE): MESSAGE`. Test: "an outcome is described as Telos text".
- **`Record.describe` of an answer no program can hold is Telos text too:** a Float that is not finite, or an `Option` or `Result` under another
  constructor, which only a damaged or foreign journal has. Rust prints the debug form of the whole value. Test: "an answer no program can hold is
  described as Telos text".
- **Quoted text keeps every non-ASCII character** but the control characters U+0080 to U+009F: `bad run ID "a\u{200b}"` in Rust holds the
  character itself here. Test: "a refused ID says what is wrong with it".
