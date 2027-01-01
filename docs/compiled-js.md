# Compiling to JavaScript

`telos compile --js` writes a program as one JavaScript module. The module is the program: each function becomes a
JavaScript function, with the part of the runtime that handlers and tasks need written in front of them. It imports
nothing, and there's no WebAssembly in it.

```sh
telos compile --js app.telos                 # writes app.telos.js, and its types in app.telos.d.ts
telos compile --js -o app.mjs app.telosc     # from an artifact, without types
```

It goes through the same checker and the same load as `telos run`, and takes the same programs. A compiled program gives
the same answers, asks its host for the same operations in the same order, and fails with the same codes and messages.

## Calling it

An entry that needs nothing of the host is an exported function:

```js
import { area } from "./app.telos.js";
area(3n, 4n); // 12n
```

The default export is the whole program:

```js
import program, { Variant } from "./app.telos.js";

program.functions; // ["area", "main"]
program.effects; // ["Ask", "Wait"]
program.signature("main"); // { params: [], requirements: ["Ask"] }

await program.run("main", [], {
  Ask: { Name: () => "Ada", Age: async () => 36n },
});
```

`run` answers each request with `handlers[Effect][Op](...args)`, and the effects in the table are what the program is
granted. Tasks ask at the same time, and a handler that throws cancels the run, whose cleanup still goes through the same
handlers. The handlers that an acquire waits on finish first, and what they give is released.

A handler that takes one more parameter than its operation has gets `{ signal }` there. The `signal` is aborted when the run
doesn't want the answer any more, because it has ended or the task that asked was cancelled:

```js
await program.run("main", [], {
  Prices: { Of: (name, { signal }) => fetch(`/prices/${name}`, { signal }).then((r) => r.text()) },
});
```

It goes by the function's `length`, so `console.log` and `(...args) => {}` get the arguments and nothing else. The
[types](#types) of a compiled module don't know of it yet.

`start`, `execution(id).step()`, `complete`, `cancel` and the rest are there for a host that wants to drive a run itself.
They're the operations of [the WebAssembly protocol](wasm-protocol.md) with JavaScript values in place of JSON. When an
entry needs one effect at several types, one handler answers for all of them, and a request says in `types` which it is.

Values are what `telos-js` uses: an `Int` is a `bigint`, a `Float` a `number`, a `List` an array, and the module exports
`UNIT`, `Tuple`, `Variant`, `RecordValue`, `RangeValue` and `Opaque` for the rest. What a host passes in is checked
against the types in the program, as in the runtime.

A defect or a broken contract throws a `TelosFailure`, with a `kind`, a `code` and in `failure` the diagnostics. If it was
compiled from source they name the file, the line and the column.

## Types

`app.telos.d.ts` says what the module gives and takes, for a TypeScript host. It imports nothing either, and it's
written again with each compile:

```ts
import program, { RecordValue, UNIT, Variant, type Phase, type Store } from "./app.telos.js";

const label = (phase: Phase): string => {
  switch (phase.tag) {
    case "Running":
      return "running";
    case "Paused": {
      const [by, since] = phase.fields; // [by: Reason, since: string]
      return `${by.tag} since ${since}`;
    }
  }
};

const store: Store = {
  Save: (phase) => {
    console.log(label(phase));
    return UNIT;
  },
};
const paused = new Variant("Phase", "Paused", [new Variant("Reason", "User"), "noon"]);
await program.run("resume", [paused, new RecordValue({ held: false })], { Store: store }); // boolean
```

So a constructor that has another name now, a field too few or an effect without its handler is an error where the host
is checked, and not in a run. The values are the ones that the module has, not converted:

| Telos                                     | TypeScript                                                                           |
| ----------------------------------------- | ------------------------------------------------------------------------------------ |
| `Int`, `UInt8`, ...                       | `bigint`                                                                             |
| `Float`, `String`, `Bool`                 | `number`, `string`, `boolean`                                                        |
| `Unit`                                    | `Unit`, whose value is `UNIT`                                                        |
| `(A, B)`                                  | `Tuple<readonly [A, B]>`, with `items`                                               |
| `List<A>`                                 | `readonly A[]`                                                                       |
| `{ x: Float }`                            | `RecordValue<{ x: number }>`, with `fields`                                          |
| a union, an `error`                       | a union of `Variant<"Phase", "Paused", readonly [by: Reason]>`, to `switch` on `tag` |
| `A?`, `Result<A, E>`                      | `Option<A>`, `Result<A, E>`, which are such unions                                   |
| a `Result` that takes any error           | `Result<A, Variant<"error">>`, after the errors that its type names                  |
| `Range`                                   | `RangeValue`                                                                         |
| another module's opaque type              | a type of its name that a host can only give back                                    |
| a function or a capability inside a value | `Opaque`, which has its text                                                         |
| `effect Store`                            | `Store`: a function for each operation, which gives the answer or a promise of it    |

Each type, error and effect that a host can come to is exported under its name. One that is taken, by a library's
declaration or by `Tuple`, `Entries` and the others that the file has itself, gets its module's name in front or a number
behind it. `Entries` has every function with its `args`, `result` and `handlers`, for a host that is generic over them.
`program.run`, `call` and `start` go by it, and so does each `step()` of a run that the host drives.

TypeScript can't say everything that the module checks:

- **The range of `UInt8`** and the others. A `bigint` out of it is refused in the call.
- **More fields than a record has.** TypeScript lets them pass, Telos doesn't.
- **Which of two handlers.** An entry that needs both `Store<Int>` and `Store<String>` asks one handler, so that takes and
  gives either.
- **The class of a value.** An object that only looks like a `Variant` has its type. Make values with the classes that the module
  exports.
- **A type parameter in `Entries`** is `unknown`. The exported functions are generic.

There are no types for a program from an artifact, which doesn't have what the checker knew, or for `--out -` and names
that don't end in `.js` or `.mjs`. If there's an `app.telos.d.ts` that `telos compile` didn't write, it's left alone.

In JavaScript, `program.declarations()` of `telos-js/wasm` gives the text, for the same `entries` as `program.compile()`.

## With `telos-js`

`telos-js/compiled` wraps the module in the same `Program` that `load` gives, so a host doesn't have to know which it has.
It loads no WebAssembly.

```ts
import * as Effect from "effect/Effect";
import * as module from "./app.telos.js";
import { compiled } from "telos-js/compiled";
import * as Telos from "telos-js/wasm/effect";

const program = compiled(module);
await program.run("main", [], { Ask: { Name: () => "Ada", Age: () => 36n } });

// Or with the Effect API.
Telos.run(program, "main", [], {
  Ask: { Name: () => Effect.succeed("Ada"), Age: () => Effect.succeed(36n) },
});
```

`start`, `open` and [tracing](tracing.md) work too. `contract()` is refused, because that needs the checker.

## In a browser

`telos-compiler.wasm` (`mise run build:wasm:compiler`) is the checker and this compiler as a WebAssembly module, with no
interpreter in it. With it a page can take source and run it:

```ts
import { TelosWasm } from "telos-js/wasm";
import { compiled } from "telos-js/compiled";

const telos = await TelosWasm.instantiate(bytes); // telos-compiler.wasm
const module = telos.load(source).compile({ entries: ["main"] });

const url = URL.createObjectURL(new Blob([module], { type: "text/javascript" }));
const program = compiled(await import(url));
URL.revokeObjectURL(url);
```

`entries` leaves out what those functions don't use, and `metered: true` counts steps. The text is what `telos compile
--js` writes, but it doesn't name its artifact, so [durable runs](#durable-runs) need a `source` of yours. A page with a
Content-Security-Policy needs `blob:` in `script-src` for the import, and `'wasm-unsafe-eval'` for the module.

The tour and the REPL on the Telos site work this way, in a web worker ([repl/README.md](../repl/README.md)). They don't
count steps: a program that runs too long is stopped by ending its worker.

## A module for each entry

A page that starts one function of a program shouldn't have to load what only the others use. `entrypoints` gives
each its own module:

```ts
const { shared, modules } = telos.load(source).entrypoints(["cart", "search"]);
```

`modules.cart` has what only `cart` uses, and `shared` has the rest. Save `shared` as `shared.telos.js`, which is what the others
import, and those beside it, under any name. Importing one adds its entry to the program:

```ts
import * as module from "./shared.telos.js";
import "./search.telos.js";

const program = compiled(module);
program.functions; // ["search"]
```

A bundler can take it from there. The runtime is in `shared`, with everything that any of the entries needs of it, and so
are the types and the places of the whole program.

## Step budgets

A compiled program runs until it's done or waits for the host. To run it a few steps at a time, compile it with
`--metered`: then `step(budget)` counts calls and turns of loops, and gives back `{ status: "paused" }` when they're used
up. Counting costs some speed, which is why it's an option.

## Durable runs

`telos-js/journal` keeps a journal of a run: every request it makes and every answer it gets. When the process is lost,
another one runs the program again on the answers so far and goes on from there. The program doesn't change, and it can
take days.

```ts
import * as module from "./booking.telos.js"; // telos compile --js booking.telos
import { durable, DurableRun } from "telos-js/journal";
import { FolderStore } from "telos-js/journal/node";

const program = durable(module, { build: "v12" });
const store = new FolderStore("runs/trip-1");
const bindings = {
  Flights: { version: "v1", class: "command" },
  Wait: { version: "v1", class: "wait" },
};

const run =
  (await store.records()).length === 0
    ? await DurableRun.start(program, store, { run: "trip-1", args: ["JFK-LIS"], bindings })
    : await DurableRun.recover(program, store, { bindings });

while (run.status.status === "waiting") {
  const { operation } = run.status;
  if (operation.effect === "Wait") break; // answer it when the message comes, in this process or another
  const booked = operation.attempts > 0 ? await airline.find(operation.id) : undefined;
  if (booked === undefined) await run.beginDispatch(operation.correlation);
  await run.answer(
    operation.correlation,
    booked ?? (await airline.book(operation.id, operation.args)),
  );
}
```

It's the native journal with [the same guarantees](../blood/journal/README.md#what-it-guarantees). If the program does
anything else than its journal says, recovering stops with a `divergence` before it writes.

What it can't do is make something outside happen exactly once. A worker can be lost after the airline has booked and
before the answer is stored. Then `attempts` is more than 0, and the host asks the airline about the `id` before it books
again. [What the host must do](../blood/journal/README.md#what-the-host-must-do) has the rest.

**A run finishes on the version it started on.** Its journal names the program (by the SHA-256 of its artifact, which the
compiled module knows), your `build`, and the versions of the bindings, and anything else is refused with `version`. So
keep the module next to the runs that use it, and start new runs on the new one. Compiling the same source with the same
`telos` gives the same program, `--metered` or not.

**A store is two functions,** so a database will do: `records()`, and `append(index, record)`, which returns once the
record is durable and throws a `StoreConflict` if there's one at `index` already. In SQL that's an insert with the run and
the index as the primary key. `FolderStore` keeps a file for each record, for Node and Bun on one machine. `MemoryStore`
is for tests.

**Runs can move between JavaScript and the `telos` command,** in both directions, because the journals are the same, byte
for byte. The other side needs the same artifact, bindings and build. `readJournalFile` and `writeJournalFile` convert
the command's files, and `cat runs/trip-1/*.record` is one.

A program that the [WebAssembly module](embedding.md) loads can have durable runs too:
`durable(telos.loadArtifact(bytes), { source: await digest(bytes) })`. With a `tracer`, a worker reports only what's new.
Spans that were open when the last one was lost come again under the same `id`, with `replayed: true`.

There are no timers, queues or leases in it. Those are the host's, as in the native journal.

## What it can't do

- **No limit on memory.** Its values are JavaScript's own, and JavaScript doesn't say what they take. So `maxBytes` is refused.
  For programs you don't trust, use the WebAssembly module, which has [one](embedding.md#a-memory-limit).
- **No limit on scopes.** `maxFrames` and `maxListItems` work. `maxScopes` is refused, because a program can't count what
  is on JavaScript's heap.
- **No checker.** Like an artifact, the module has only the program. To check source in a browser, see
  [above](#in-a-browser).

## How it works

Telos code can stop anywhere: an operation can wait for the host, a clause can keep its continuation and resume it later,
and a task can give way to another. JavaScript functions can't. So a compiled function runs like any other until something
has to wait. Then each function on the stack returns a signal, and leaves a frame behind with its variables and its place.
Those frames are the continuation. To go on, a second version of the function starts from the frame.
In a program that uses `Task.Delegate` each function also lists, by place, which of those variables it may still read, so that the
runtime can tell who still has a resolver.

- **A call that needs generic effects**, such as `Codec.encode(value)`, runs inside an installation for every part of the
  type. What they install is written once, and one function of the runtime installs them all.
- **Calls and loops** are plain JavaScript calls and loops, and so are clauses that don't name their continuation. Nothing
  is kept for them until something waits.
- **Deep recursion** moves to the heap after 600 calls, so a program isn't bound by JavaScript's stack.
- **An `Int`** is a JavaScript number up to 2^53 and a `bigint` past it. Every operation checks which.
- **A whole expression** has one test in front, for the values that the program's types say it gets. `(v.dx + p.x) * 0.5` is
  JavaScript arithmetic if the end of it is a finite number. If the test fails, the code that checks every step runs from the
  start. Types are only a guess for that, because a host can pass something else. A wrong guess is slower and never gives
  another result.
- **Lists and records** are updated in place when nothing else can see them, by the same rules as in the runtime.
  `xs = [..xs, x]` adds to the list that's there, so building one in a loop doesn't copy it each time.

The compiler is in `blood/js/`, with the tests in front of expressions in `fast.blood`, and works on the same loaded
program as the interpreter. `blood/js/runtime.js` is the runtime, and
[a program carries what it uses of it](#what-a-program-carries).

## What a program carries

Functions, implementations and types that the entries can't reach aren't in the module, whichever file they're in. So
importing a module costs nothing by itself, only what you use of it.

It's the same with the runtime. `blood/tools/gen_js_runtime.py` cuts it into its declarations, and a program gets the ones
that its own code names, those that they name, and so on. The loop that runs a program has a case for every kind of frame,
which would keep nearly all of it. So a case in `runtime.js` can say what it's for:

```js
    //#if kind BOUNDARY
    case BOUNDARY:
      pop();
      return;
    //#end
```

It's written only if some code that's kept makes such a frame. A program without tasks has no scheduler, and one without
handlers has nothing of what they need. `blood/tools/check_size.py` checks that, with a limit on the size of a few programs.
What a host can ask of any program is always there: `run`, `start` and the rest, tracing, and the checks on its values.

## Size and speed

`node blood/tools/bench-js.mjs` compares both on the programs in `bench/vm`. These are from Node 22 on a shared cloud
machine, in milliseconds, each program warm in the same process, the median of three runs. The WebAssembly engine here
is the runtime-only module, which interprets.

| Program                                              | WebAssembly | Compiled |       |
| ---------------------------------------------------- | ----------: | -------: | ----: |
| `arith_loop`: a loop with arithmetic                 |        22.6 |      6.8 |  3.3x |
| `calls`: 10,000 function calls                       |        0.65 |     0.08 |  7.9x |
| `fib`: recursion                                     |         6.0 |      1.7 |  3.5x |
| `tail_rec`: tail calls                               |        23.3 |     12.9 |  1.8x |
| `closures`: closures                                 |        11.4 |      2.7 |  4.2x |
| `lists`: lists                                       |        24.1 |      4.9 |  4.9x |
| `codec`: encoding and decoding records as JSON       |        24.2 |     18.1 |  1.3x |
| `dispatch`: operations with a handler in the program |         3.2 |      1.4 |  2.3x |
| `effects_state`: handlers with state                 |        40.9 |     11.7 |  3.5x |
| `install`: installing handlers                       |         7.2 |      2.7 |  2.7x |
| `effects_resume`: handlers that resume               |        36.0 |     22.7 |  1.6x |
| `resume`: a generator                                |        12.3 |      9.6 |  1.3x |
| `fork_join`: forking and joining tasks               |         2.3 |      3.1 |  0.7x |
| `host_calls`: 10,000 operations answered by the host |       294.6 |     15.1 | 19.5x |

In a browser, checking and compiling an input takes about 10 ms longer than the interpreter takes to start on it, so a
program that does next to nothing answers later, and one that takes longer than that answers sooner.

A small program compiles to 14 KB with gzip, or 20 KB if it forks tasks, and most of that is the runtime. The
[runtime-only module](artifacts.md#running-in-javascript-the-runtime-only-wasm-module) is many times that, and a program
comes on top. The first call is slower than the ones after it, because JavaScript engines start out interpreting too.

## How it is tested

`blood/tools/check_js.py` compiles the programs in `blood/golden/expected` that have commands, and compares each
event with the recording: answers, requests, messages and places. Then it does the same for every operation of the integer
types at its limits, for every construct on values of every type, right or wrong, for 400 made-up programs that grow
lists other parts of the program hold too, and for 300 that calculate, with numbers at the ends of their types. A host can pass a value of the wrong type, and a compiled program has to refuse
it where the runtime does.

`blood/tools/check_js_types.py` holds the types to the same recordings. For every call it writes down as TypeScript what went in, what
came out and what passed between the program and its host, about 9,000 values in all, and has the type checker look at that.
`test/compiled-types.test.ts` checks and runs a host that uses the types, with mistakes that they have to find.

`test/compiled.test.ts` runs the same program both ways through `telos-js`, with promises, Effect and a tracer.

`blood/tools/check_js_journal.py` holds the JavaScript journal to the native one, which is
[checked against a model](../blood/journal/README.md#crashes-and-two-workers-checked-against-a-model). On the model's six
programs it follows every journal that workers can leave, with one dispatch and two cancellations. From each it tries every
call, and spoils every append: another worker is first, or the append fails, with the record stored or not. Then come random
runs of eleven programs, and journals with something wrong in them. Both have to say the same and write the same bytes.
