# Answer contracts and request descriptions (Rust implementation)

Spec §5.9, §5.9.1, §6.1.4 and §13.1. Where the spec leaves the surface syntax
open, the spellings below are **provisional**: the least surprising form that
fits the existing grammar. Unsupported forms fail at load, never at run time.

## Completion clause (provisional spelling, §13.1)

```telos
impl collect() for Counter {
    mut seen = 0
    Next with resume => {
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

## Request descriptions (§5.9 "Proposed spelling")

```telos
let request = describe Directory.Find(Counter.Next)   // Op<Directory, Int>
Op.invoke(request)                                     // performs Find now
```

- `describe F.Name(args)` / `describe F.Name` evaluates the arguments once, in
  order, and does not dispatch. Only a fully applied operation named through its
  effect is accepted: an explicit receiver (`describe c.Next`), holes and other
  calls are rejected at load.
- `Op.invoke(request)` performs the stored operation under the evidence current
  at the invocation, like writing `F.Name(args)` there. Each invocation is a new
  request; invoking a description never reuses a continuation, so one-shot
  resumption is unchanged.
- A description carries no installation and no requirement until invoked.

## Request patterns and indexed answers (§5.9.1)

```telos
fn answer<A>(request: Op<Directory, A>) -> A {
    match request {
        Directory.Find(id) => id + 1    // here A = Int
        Directory.Count => 0
    }
}
```

- `F.Op(patterns)` matches a description of that operation and its stored
  arguments; matching never performs it. A `match` on `Op<F, A>` must cover every
  operation of `F` (or use `_`).
- Type parameters `fn f<A>` are rigid in the body: `A` is refined only inside an
  arm whose request pattern fixes the operation's answer.
- Generic effects (`effect E<T>`) are still rejected by the parser.
