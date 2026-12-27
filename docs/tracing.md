# Tracing a run

The host traces a Telos program, and the program has nothing to do with it. The runtime tells
the host when each effect operation and each forked task starts and ends, and the host turns
that into spans of whatever tracing library it uses. An operation has a name already
(`Approval.Wait`), so there is nothing to annotate, no library to import and no `requires` to
add.

Without a tracer the runtime keeps nothing: a run pays one test per operation and fork.

## In Effect

There is nothing to turn on. When the app has a tracer, `Telos.run`, `Telos.runWith`,
`Telos.call` and the bindings of `telos bind --target effect-ts` make ordinary Effect spans
under the caller's current span:

```ts
const program = Telos.run(checkout, "main", [], {
  Store: { Read: (key) => sql`select ...`.pipe(Effect.withSpan("db.query")) },
}).pipe(Effect.withSpan("POST /checkout"));
```

```
POST /checkout
  main
    Prices.Of          telos.handler = impl Cached
      Store.Read       telos.handler = host
        db.query
```

The runtime is asked for nothing when nobody would see the spans: no tracer is installed,
`Effect.withTracerEnabled(false)` is on, or the trace is not sampled. Provide `Telos.Tracing`
to [report values or leave effects out](#what-is-recorded).

## In plain JavaScript

Give the program a `Tracer`. For OpenTelemetry:

```js
import { context, trace, SpanStatusCode } from "@opentelemetry/api";

const otel = trace.getTracer("telos");
const contextOf = (parent) =>
  parent === undefined ? context.active() : trace.setSpan(context.active(), parent);

program.traceWith({
  start: (span, parent) =>
    otel.startSpan(
      span.name,
      { attributes: { "telos.task": span.task, "telos.handler": span.by } },
      contextOf(parent),
    ),
  end(span, { outcome, error }) {
    if (outcome === "error" || outcome === "defect") {
      span.setStatus({ code: SpanStatusCode.ERROR, message: error });
    }
    span.end();
  },
  within: (span, handler) => context.with(contextOf(span), handler),
});
```

Every later run of the program is traced, `call` and generated bindings included. The first
span of a run is the run itself, named for its entry and with no parent. `within` runs the
handler of a request inside its span, so that spans the handler makes are children of it.

## What a span is

**An operation** is a span from its request to the answer its performer gets, whoever answers
it: the host, an `impl` or an actor. What a handler's clause does on the way is
inside it.

| What the handler does                            | The operation's span                                                                                                                                   |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Returns the answer                               | Ends with the clause.                                                                                                                                  |
| Resumes late                                     | Ends at `resume(v)`, when the performer goes on. The rest of the clause runs in the span around the installation: it is no part of the operation.      |
| Never resumes                                    | Ends with the clause, `abandoned`. So do the operations that were open in the continuation it discarded, unless something ended them before.           |
| Resumes twice                                    | It can't: the second `resume` is a defect. The span ended with the first.                                                                              |
| Runs in an actor                                 | One span, from the call to the reply, so it includes the wait for calls ahead of it. The clause runs on the actor's task and inside the caller's span. |
| Is the host, for a `Wait.Choose` or a `Wait.Map` | One span for the whole choice. Each of its requests names that span.                                                                                   |

**A forked task** is a span from its `Task.Fork` to its exit, under the span that forked it. So
is the task that serves an actor.

**The run** is span 0. The host has it already: it starts the run and sees how it ends.

A function call is no span, and neither are `Task.scope`, `Join` and `bracket`.

A span ends in one of five ways:

| Outcome     | Meaning                                                                                                                                   |
| ----------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `ok`        | The performer got its answer, or the task its value.                                                                                      |
| `error`     | The answer is an `Err`, or an expected error ended the clause or the task. The end names the error's constructor.                         |
| `defect`    | A defect ended it. The end names the defect's code.                                                                                       |
| `cancelled` | Cancellation ended it.                                                                                                                    |
| `abandoned` | Nobody waits for the answer any more: its handler finished without resuming, or the program left the code that waited (`exit`, `return`). |

Children end before their parents, with two exceptions. An actor goes on with a call whose
caller was cancelled. And a clause that ignores its continuation (`Stop(e), _ => ...`) discards
it first, which ends the operations open in it before the clause is done.

## What is recorded

Names, handlers, task paths, outcomes, error constructors and defect codes. They come from the
program's text, so they hold no data of a run.

- **`values`** adds the arguments, answers and errors. They can hold secrets, so a host has to
  ask for them.
- **`skip`** leaves out the operations of the effects it names, such as a counter read in every
  iteration of a loop. What happens inside one goes under the span around it.

## Implementing it in another host

Any language that runs the [Wasm module](wasm-protocol.md) can do this, and the native API in
`blood/embed/trace.blood` has the same shape. A host does five things:

1. **Ask.** Pass `"trace": {"values"?: bool, "skip"?: [effect]}` to `start`. Without it nothing
   below happens.
2. **Read `events`** in the response to every `step`, `complete`, `complete_together` and
   `cancel`, in order, and look at the clock then. A step that ends the run with a defect has
   them in its `error`. The module has no clock. So that the host's
   is right, a step of a traced run returns `paused` as soon as something starts or ends. Step
   again, as after any pause.
3. **Start and end spans.** An event is one of

   ```json
   {"start": 3, "parent": 1, "task": "0", "effect": "Store", "op": "Read", "by": "host", "args": [...]}
   {"start": 6, "parent": 0, "task": "0", "effect": "Setting", "types": ["Int"], "op": "Get", "by": "host"}
   {"start": 4, "parent": 0, "task": "0.1"}
   {"start": 5, "parent": 0, "task": "0.2", "actor": "counting"}
   {"end": 3, "outcome": "error", "error": "NotFound", "value": ...}
   ```

   `types` are the type arguments of a generic effect that the host answers, as in the request.
   `by` is `host`, or `impl` or `actor` and a name. `actor` marks the task that
   serves one. `args` and `value` are there only with `values`. Put a span whose parent has
   ended (the first exception above) under the run.

4. **Run each handler inside its span.** In a traced run a request carries `"span": 3`, in
   `step`, `pending`, `outstanding` and `withdrawn`.
5. **End what is open when the run ends.** There is no event for it: a defect or a run the host
   abandons can leave spans open. End them, newest first, and then the run.

### Numbers, and runs that replay

Spans are numbered from 1 in the order the program requests operations and forks tasks. That
order is part of what replay reproduces (spec §2.4, §10.1), and a skipped operation uses up its
number too. So a span has the same number every time a run's history is executed again, in any
process and with any trace options. A durable host can derive a span's identity from the run's
ID and the number, and drop the events of the part it only replays.

The native journal does the second half. Load the program with `DurableProgram.traced`, and
`DurableRun.take_events` marks each event of the replayed part. A replacement worker reads
from the marked ones which spans are still open and what they are called, reports only the
rest, and ends the open ones when their turn comes. What ran after the journal's last record is
not marked: the worker that died may have reported it or not, and the number tells that it is
the same span.

`telos-js/journal` does it for the host. Its `tracer` hears of a replayed span only if it is still
open where the journal ends, and then as `{ ...span, replayed: true }` with the `id` it had.

## What it costs

On the workloads of `bench/vm` that do little but perform operations, natively, a run with
tracing off takes as long as before (within 3%, the noise of the machine), and one with it on
1.2 to 1.7 times as long as in the interpreter, before the host does anything with the events. A traced run is
never machine code, so where that makes a program 10 times faster, tracing it takes that back. In Node each pause is a
call into the module and some JSON on top: about 9 µs an event on the same machine. Leave chatty effects out
with `skip`.
