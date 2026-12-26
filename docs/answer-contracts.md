# Answer contracts and request descriptions

## Completion clause (§6.1.4, provisional spelling, §13.1)

```telos
impl Collect for Counter {
    mut seen = 0
    Next, resume => {
        seen = seen + 1
        resume(seen)
    }
    return(result) => (seen, result)
}
```

- `return(pattern) => body`, at most one per `impl`, among its clauses.
  `return` is already a keyword, so the clause cannot be confused with an operation.
- It maps the handled expression's value `T` to the installation's answer `R`.
  Without it the answer is the handled value (identity, `R = T`).
- The pattern must be irrefutable (checked at load).
- Every clause's value and every `resume(v)` result has type `R`; the checker
  rejects an installation whose clauses and completion disagree.
- It runs once, only when the handled expression completes normally, in the
  handler context outside the installation (its own requests reach the
  enclosing handlers). An expected error or a control transfer leaving the body
  skips it. After a `resume(v)`, the completion's value is what `resume` returns.
- Only `impl` declarations parse a completion clause; machines do not.

## Request descriptions

Spec [§5.9](../spec/05b-generic-effects-and-rows.md#59-typed-operation-descriptions) has the rules for
`Effect<F>.Op(args)`, `Effect.perform` and patterns on requests. [`packed.telos`](../conformance/extensions/cases/descriptions/packed.telos)
keeps requests with different answer types in one list, and [`std/protocol`](../lib/std/README.md#stdprotocol)
derives codecs for the operations of any effect.
