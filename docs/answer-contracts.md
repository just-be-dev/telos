# Answer contracts and request descriptions

The examples below follow spec §5.9, §5.9.1, §6.1.4 and §13.1. Where the spec
leaves syntax open, treat the spelling as provisional. The loader rejects
unsupported forms before the program runs.

## Completion clause (provisional spelling, §13.1)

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

## Answers that come later (§9.4.3)

```telos
error Closed

effect Inbox =
    | Next -> Result<String?, Closed>
    | Close -> ()

impl Mailbox for Inbox {
    mut waiting: List<fn(Result<String?, Closed>) -> Bool> = []
    Next, reply => {
        waiting = [..waiting, reply]
    }
    Close => {
        for reply in waiting {
            reply(Err(Closed))
        }
    }
}
```

- `Mailbox` keeps what `Next` names after the comma, so that is the caller's reply. In an implementation that keeps none, it is the
  continuation (§7).
- `reply` takes the operation's exact answer. A clause body gets missing layers added (`"hi"` for `Some("hi")` or
  `Ok(Some("hi"))`), but an argument doesn't, so a reply spells them out.
- A clause that names its reply answers only with it. Its own value is dropped, and a failure that leaves it is a checker error.
- Only `actor` can run such an implementation. The checker shows it as `Mailbox: Mailbox for Inbox, only in an actor`. It is another
  type than `Impl<Inbox>`, so a function that takes one of those refuses it.

## Request constructors (§5.9)

```telos
let request = Effect<Directory>.Find(Counter.Next) // Effect<Directory, Int>
Effect.perform(request) // performs Find now
```

The first line calls `Counter.Next` once and saves the result as the argument
to `Directory.Find`. Only the second line calls `Find`. Perform the same
description again and you'll make another `Find` request with the same
argument, without calling `Next` again.

Selecting a payload constructor such as `Effect<Directory>.Find` yields a
pure function. Applying it evaluates each argument once in source order.
A nullary selection such as `Effect<Counter>.Next` builds a request immediately.
A receiver instance cannot serve as an interface type.

```telos
type Lookup = Effect<Directory, Int>
let find = Lookup.Find
let requests = ids |> List.map(find)
```

The answer index limits which constructors are available. A constructor
selected through `Effect<Directory>` also retains its precise answer until
the request is packed.

A description captures no handler installation and adds no requirement for
the stored operation until you perform it. `Effect.perform(request)` uses the
evidence in scope at the call site, just like writing `F.Name(args)` there.
Each call creates a fresh request, so it never reuses a one-shot continuation.

## Request patterns and indexed answers (§5.9.1)

```telos
fn answer<A>(request: Effect<Directory, A>) -> A {
    match request {
        Directory.Find(id) => id + 1 // here A = Int
        Directory.Count => 0
    }
}
```

- `F.Op(patterns)` matches a description of that operation and its stored
  arguments; matching never performs it. A `match` on `Effect<F, A>` must cover every
  operation of `F` (or use `_`).
- Type parameters `fn f<A>` are rigid in the body: `A` is refined only inside an
  arm whose request pattern fixes the operation's answer.
- For generic effects (`effect E<T>`), see [Generics and rows](generics-and-rows.md).

## Requests with different answer types (§5.9.3)

Use `Effect<F>` when the caller knows the interface but each request can
have a different answer. The [executable example](../conformance/extensions/cases/descriptions/packed.telos)
stores a read returning `String` and a write returning `Unit` together.
Run it with `telos run conformance/extensions/cases/descriptions/packed.telos`.

```telos
fn perform_encoded<F, A>(request: Effect<F, A>, encode: fn(A) -> String) -> String requires F {
    encode(Effect.perform(request))
}

fn observe(request: Effect<Workspace>) -> String requires Workspace {
    match request {
        Workspace.Read(_) as read => perform_encoded(read, fn(text) {
            text
        })
        Workspace.Write(_) as write => perform_encoded(write, fn(unit) {
            "written"
        })
    }
}
```

The operation pattern gives the alias its answer type. Passing the wrong
encoder is a type error. Each arm produces the same output type, so the
caller can process the entire list without learning any hidden type.

### Protocol design for #9

A protocol for a concrete interface can own the exhaustive match above.
For each operation, choose the answer codec in the protocol's scope and
pass its encoder to a generic helper. Derivation can generate these arms
from the checked interface. A caller generic over `F` delegates to the
protocol because it cannot enumerate the operations of an abstract `F`.

This approach uses ordinary function arguments and pattern aliases. A
general unpacking block would also need rules preventing an abstract
answer type from escaping through results, captured variables and closures.
The restricted match avoids introducing that type into user code.

Decoding should return a packed request without calling a tool. Only
execution needs the implementation of `F`, selected at the point of use.
The example's string functions illustrate the type relationship. Wire
formats, codec derivation and protocol generation remain separate work.
