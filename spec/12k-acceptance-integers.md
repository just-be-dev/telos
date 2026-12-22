<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.29 Modules and dynamic loading](12j-acceptance-modules.md) · Next: [13. Decisions for the next revision; design references](13-decisions-and-references.md)
<!-- spec-nav:end -->

### 12.30 Integer types

These cases use the rules of §2.3.9 and the integer patterns of §2.3.7.

| Case | Expected outcome |
| --- | --- |
| Evaluate `9223372036854775807 + 1` as an `Int` on every target | Return `9223372036854775808`. A 32-bit, 64-bit or big-integer fast path gives the same result. |
| Pass a `BigInt` to a function that takes an `Int` | Accept. They are one type. |
| Pass an `Int64` to a function that takes an `Int` | Reject the type mismatch. Accept `Int.from(x)`. |
| Write `let level: UInt8 = 256` or `let level: UInt8 = -1` | Reject the literal. |
| Write `let low: Int8 = -128` | Accept. The sign belongs to the literal. |
| Evaluate `x + 1` and `1 + x` for `x: UInt8` | Both are `UInt8`. For `x = 255` both are defects at the `+`. |
| Write `let n = 5`, then pass `n` as a `UInt8` | Reject the type mismatch. `n` is an `Int`. |
| Add an `Int32` and a `UInt32`, or compare an `Int8` with an `Int16` | Reject the type mismatch. |
| Evaluate `-128 / -1` and `-128 % -1` on `Int8` values | The division is an overflow defect. The remainder is `0`. |
| Evaluate `3 - 5` on `UInt8` values, or `-x` for `x: UInt8` | The subtraction is an overflow defect. Reject the prefix minus. |
| Evaluate `UInt8.wrapping_add(200, 100)` and `UInt8.checked_add(200, 100)` | Obtain `44` and `None`. |
| Evaluate `Int8.shift_right(-128, 7)` and `UInt8.shift_right(128, 7)` | Obtain `-1` and `1`. |
| Evaluate `UInt8.shift_left(1, 8)` | A defect at the call. |
| Call `UInt8.from(n)`, `UInt8.checked_from(n)` and `UInt8.wrapping_from(n)` for the `Int` `n = 300` | Reject the first. The others give `None` and `44`. |
| Match a `UInt8` with `0`, `1..127` and `128..255` | Accept without a wildcard. Reject the match when `255` is left out. |
| Use the pattern `256` or `200..300` on a `UInt8` | Reject the bound. |
| Pass `300` from the host for a `UInt8` parameter | The host boundary refuses it. No script code runs. |

<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.29 Modules and dynamic loading](12j-acceptance-modules.md) · Next: [13. Decisions for the next revision; design references](13-decisions-and-references.md)
<!-- spec-nav:end -->
