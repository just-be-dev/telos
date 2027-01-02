<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.7–12.9 Implementation resolution, optionality, completion modes](12d-acceptance-resolution-and-completion.md) · Next: [12.16–12.20 Scoped implementations, testing contracts, operation descriptions](12f-acceptance-implementations-and-testing.md)
<!-- spec-nav:end -->

### 12.10 Unified computation rows

| Case | Required outcome |
| --- | --- |
| Compare `Int` with `Result<Int, Never>` | Neither type determines the requirements. Only the latter produces a result. |
| Check a body always returning `42` against `Result<Int?, E>` | Keep both completion labels and produce `Ok(Some(42))`. |
| Combine two absence contributions and two failure sets at one boundary | Keep one absence label and a single result layer with the union of errors. |
| Resolve `Display<List<Int>>` alongside absence, failure and `Database` | Reduce only the display requirement and its prerequisites. |
| Infer the callback of §7.2 | Return `Ok(None)` for absence and `Err(e)` for failure. Only failure triggers retry. |
| Instantiate ordinary list mapping with an optional callback result | Retain the option in each element. Do not short-circuit on absence. |
| Pass a completion label to a requirement-only row variable | Reject even if the variable was initially unconstrained within its category. |

### 12.11 Signature lists

| Case | Required outcome |
| --- | --- |
| Check `Result<User?, NotFound \| Unavailable> requires { Users, Logger }` | Allow either error and require both capabilities. Preserve optional success. |
| Extend `Result<A, Timeout \| ..E> requires { Clock, ..R }` | Merge errors into the error set and capabilities into the requirement row. |

### 12.12 Expansion across row categories

| Case | Required outcome |
| --- | --- |
| Apply `parse_age` to a record with extra fields | Preserve their types and roots and replace only the age field on success. |
| Destructure a record whose only restricted field is explicitly removed | Its remainder retains no root from that field alone. |
| Spread two records with an overlapping field | Reject the implicit collision. |
| Write `{ quote(3), sign(2)! }`, `{ total(xs) \|x\| { x }, n }` or `{ quote(3), }` | Name each field after the function it calls (§2.3.2). |
| Write `{ quote(3) }` | Evaluate the block. |
| Write `{ quote(3), quote(4) }` | Reject the second `quote` like any duplicate field. |
| Write `{ x, List.map(xs, f) }`, `{ x, Some(1) }`, `{ x, quote(3) + 1 }` or `{ x, (quote(3)) }` | Reject each field without a written name. |
| Use a record remainder as an error set | Reject the category mismatch. |
| Map and traverse a callback whose first answer is `Ok(None)` | Map retains the answer and continues. Traverse stops and returns `Ok(None)`. |
| Expand `A? ..R` when `R` contributes absence | Preserve two optional layers. |
| Apply postfix `*` to a full-row callback with a result layer and an opaque optional payload | Propagate only the designated result layer. Preserve an absent payload as successful data. |

### 12.13 Variant expansion and named error sets

| Case | Required outcome |
| --- | --- |
| Expand two unions with independently declared `Open` constructors | Keep both identities and require qualification when ambiguous. |
| Expand a shared constructor along two paths | Keep one alternative for identical payloads. Reject incompatible payloads. |
| Pass a mouse event to an input event consumer | Widen without wrapping. Reject the reverse without narrowing. |
| Match only the known constructors of an open row | Reject unless the tail is provably empty. |
| Handle only `Number(0)` or a guarded payload | Keep the constructor in the remainder. |
| Dispatch `Save` through §2.3.3 | Forward the original value to the callback once. Skip the callback for a click. |
| Extend a recursive expression union by simple expansion | Keep original child types. Only explicit recursive instantiation changes them. |
| Expand `LookupError` into a larger error set | Keep the original occurrences and identities. Reject an ordinary variant as an error. |
| Reload a persisted variant after runtime tag reassignment | Recover the same logical constructor through the pinned schema. |

### 12.14 Interface projection and forwarding

| Case | Required outcome |
| --- | --- |
| Pass `Storage` to `inspect` | Preserve identity and lifetime. Reject a write through the narrower parameter. |
| Supply unrelated capabilities with matching method signatures | Reject projection without declared inclusion. |
| Inherit one operation through two paths | Require one route for identical contracts. Reject incompatible instantiations. |
| Supply two incoming capabilities projecting to `Reader` | Reject ambiguous lookup. An exact incoming `Reader` resolves it. |
| Install a reader inside an audited store | Follow the selections in §6.1.2 even after inlining. |
| Resolve a canonical reader with only a canonical storage implementation available | Leave the reader requirement unresolved. |
| Omit a required clause without a spread | Reject the incomplete implementation. |
| Install `AuditWrites` with no outer storage | Keep the outer storage requirement. Never recursively forward to the new installation. |
| Discard a continuation reached through a spread | Run intervening cleanup once without an extra forwarding resumption. |
| Transfer a forwarding capability backed by fiber-local state to a child | Reject the transfer. Forwarding preserves dependencies. |

### 12.15 Operation records and extraction

| Case | Required outcome |
| --- | --- |
| Select a payload operation without applying it | Retain the callable and its invocation requirements. Perform no operation. |
| Run `compare_views` with distinguishable stores | Use the original store for the bound method and the second store for the default slot. |
| Escape a bound operation via a collection | Reject the retained scoped receiver even if the forwarded target outlives it. |
| Supply an ordinary record matching the interface's field names | Reject implicit capability construction. |
| Invoke a projected, forwarded operation with an answer-changing outer clause | Deliver the private answer to the correct destination without exposing it to the caller. |
| Call a reusable operation twice | Obtain distinct one-shot owners if both invocations capture. Reject resuming either owner twice. |


<!-- spec-nav:start -->
[Index](README.md) · Previous: [12.7–12.9 Implementation resolution, optionality, completion modes](12d-acceptance-resolution-and-completion.md) · Next: [12.16–12.20 Scoped implementations, testing contracts, operation descriptions](12f-acceptance-implementations-and-testing.md)
<!-- spec-nav:end -->
