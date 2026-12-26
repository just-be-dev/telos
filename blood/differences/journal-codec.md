# What the journal codec refuses, and how it prints

The tests are in `journal/`.

- **A tuple of fewer than two items does not encode.** It could not be read back, so the journal could not be recovered. `encode_value` fails:
  `a tuple has two or more items, got 1`. Test: "a value a host built by hand is made canonical or refused".
- **Host values built by hand.** `HostValue` holds record fields in a vector and an `Int` as text. Fields in any order and digits with
  leading zeros or `-0` are written in the canonical form. A record that names a field twice, and an `Int` that is not decimal digits, fail to
  encode. Same test.
- **Deep values.** A journal answer nested 200,000 deep is read, written and dropped without recursion. Test: "deep values do not recurse".
- **`Record.describe` of an outcome is Telos text:** `done VALUE`, `cancelled` or `failed (KIND CODE): MESSAGE`. Test: "an outcome is described as
  Telos text".
- **`Record.describe` of an answer no program can hold is Telos text too:** a Float that is not finite, or an `Option` or `Result` under another
  constructor, which only a damaged or foreign journal has. Test: "an answer no program can hold is described as Telos text".
- **Quoted text keeps every non-ASCII character** but the control characters U+0080 to U+009F. Test: "a refused ID says what is wrong with it".
