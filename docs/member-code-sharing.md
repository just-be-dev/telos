# Sharing code across member families

The checker can infer the requirements of a structural traversal while its family is unknown. The current lowering still expands the traversal when the family becomes concrete. This investigation separates two places where that expansion costs code.

## Forwarding functions

Consider a function that calls a member-polymorphic helper twice.

```telos
fn pair<A, B>(a: A, b: B) {
    (display(a), display(b))
}
```

Its body never inspects a member. Each call to `display` needs just one family. The current compiler specializes the whole function for each distinct ordered pair used by the program.

The existing callback machinery can express a shared version.

```telos
fn pair(f, g, a, b) {
    (f(a), g(b))
}
```

Pass `display` in both callback positions. Each argument independently determines which body to call and which implementations to use. An automatic transformation could insert those arguments during lowering and leave the source signature unchanged.

### Experiment

Run `cargo run -p telos --example member_sharing` from the repository root. The [experiment](../crates/telos/examples/member_sharing.rs) generates two-member tagged unions and uses every ordered pair. Each call displays an integer and a string. Every other diagonal switches the integer implementation through a scoped installation. The experiment checks both programs, compares their complete runtime output, and counts function declarations in each elaborated program.

| Families | Ordered pairs | Original pair bodies | Shared pair bodies | Display bodies in either version |
| -------: | ------------: | -------------------: | -----------------: | -------------------------------: |
|        1 |             1 |                    1 |                  1 |                                1 |
|        2 |             4 |                    4 |                  1 |                                2 |
|        4 |            16 |                   16 |                  1 |                                4 |
|        8 |            64 |                   64 |                  1 |                                8 |

All outputs agreed. These counts measure the named bodies after elaboration. They exclude adapter closures and call-site expressions. Measuring total IR size, load time, allocations, and execution time is necessary before deciding when this transformation pays off. A program using a single family pair saves no bodies here.

**Recommendation.** Start by sharing forwarding functions. Give them hidden callable parameters for the member operations they delegate. Share code across calls while selecting the scoped evidence independently at each invocation. Keep direct specialization when the extra indirect calls cost more than the saved code.

## Functions that inspect members

Sharing `display` itself needs a way to bind an arbitrary member payload and select the corresponding evidence. A tag string alone cannot select an implementation. Two instances of the same nominal type can carry different payload types, and two calls on the same type can have different scoped implementations.

The VM already carries most of the necessary data.

- [Variant values](../crates/telos-runtime/src/value.rs) retain the nominal family, constructor tag and fields.
- [Request dispatch](../crates/telos-runtime/src/handlers.rs) has the interface, operation index and evaluated arguments. Performing the request still requires dispatch evidence.
- [Match lowering](../crates/telos-runtime/src/patterns.rs) currently builds fixed patterns and arms. [Evidence lowering](../crates/telos-check/src/lift.rs) uses fixed slot names.

A possible design is a compiler-generated table for each concrete traversal. Each entry identifies a member, how to package its fields, and the slot indices needed by the shared arm. Variants use family and tag. Requests use interface and operation index. Keep the table immutable and pass the selected implementations in a separate invocation frame. Repeated keys can share a slot. A different scoped installation can reuse the table.

For example, `Count(Int)` and `Size(Int)` both select the same `Show<Int>` slot, while `Message(String)` selects a separate slot. The table maps each constructor to its slot. The caller decides what implements that slot. This also works for operations with distinct arguments and the same answer type.

Before sharing an arm, prove its lowering is uniform across members. A guard must preserve source order and fallthrough. A scrutinee must run once. Nullary, single and multiple fields must still produce unit, one value and a tuple respectively. Check explicit cases, indexed answers, evidence capture across suspension, scoped lifetimes, and continuation ownership. Retain specialized arms for member-specific conversions or control flow until those cases have equivalent shared lowering.

A nested match that needs `Combine<X, Y>` for every pair of payloads can still require a product of evidence keys. Sharing instruction bodies does not remove that information. Measure independent forwarding and genuinely paired requirements separately.
