# lib/worker

A Telos program as a [Cloudflare Worker](https://developers.cloudflare.com/workers/). A function takes a request and gives
a response:

```telos
import http
import http {Request, Response}

effect Clock =
    | Now -> String

fn fetch(request: Request) -> Response requires Clock {
    match request.path {
        "/" => {
            let now = Clock.Now
            http.text("It's {now}")
        }
        path => http.text("There is nothing at {path}") |> http.status(404)
    }
}
```

The program goes up as JavaScript ([Compiling to JavaScript](../../docs/compiled-js.md)), so there's no WebAssembly in the Worker. The
example above is about 20 KB with gzip, most of it the runtime, which stays the same size as a program grows.

## Making one

Compile the program, and give it to `worker` with an answer for each of its effects:

```ts
import { buildWorker } from "telos-js/worker/build";
await buildWorker("app.telos"); // checks it and writes app.telos.js
```

```ts
import { worker } from "telos-js/worker";
import * as app from "./app.telos.js";

export default worker(app, () => ({
  Clock: { Now: () => new Date().toISOString() },
}));
```

[examples/worker](../../examples/worker/README.md) has both, and deploys them with [alchemy](https://alchemy.run).

## Actors

An [actor](../actor/README.md) runs as a [Durable Object](https://developers.cloudflare.com/durable-objects/). Export a class for each
one, with the name of its `pub let`, and give `places` to the Worker, which sends them:

```ts
import { worker } from "telos-js/worker";
import { actor, places } from "telos-js/worker/actors";
import * as app from "./app.telos.js";

export class Room extends actor(app, "rooms") {}

export default worker(app, places);
```

Bind the class under the name that the program has in `At<Room>("Room", ..)`:

```ts
Cloudflare.Worker("App", { main: "worker.ts", env: { Room: Cloudflare.DurableObject("Room") } });
```

There's one object for each name that the program uses, and it takes one message at a time. The state, the timers and the
messages it sent are stored together when a message is done, and its answers leave after that. If a message fails, nothing that it
did is stored. [examples/rooms](../../examples/rooms/README.md) is a whole Worker.

- `actor(module, name, effects)`: `name` can also be a function that takes a `Letter`, as for a state that had
  [another shape](../actor/README.md#changing-the-state). `effects(env, state)` gives what the actor needs besides other actors, as in `worker`.
- A Worker with more effects adds them: `worker(app, (env) => ({ ...places(env), Clock: { .. } }))`.
- **What was sent is stored on both sides:** the sender forgets a message once the other object has it. It keeps trying, from a
  second up to an hour apart, also if nothing is bound under that name yet. An alarm wakes an object that was lost in between.
- **A message or timer that fails** is tried again after 2 and after 10 seconds, and then put aside. The others go on meanwhile.
  Losing the object in the middle of one counts too.
  `failed()` of the object lists those, with the reason, and `retry(id)` tries one again. Both are for your own Worker:
  `await env.Room.getByName("lobby").failed()`.
- **Jobs** need the function that does them, and which of their effects can be asked again:
  `actor(app, "shops", effects, { work: "shop_work", bindings: { Model: { version: "v1", class: "observation" } } })`.
  - `effects` answers for the actor and its jobs. After its arguments a handler for a job gets `{ job, id, attempt, signal }`. Give
    the `id` to a provider that knows a request again by it. `signal` is aborted when nobody wants the answer any more. All jobs
    of an object get the same handlers for as long as it lives.
  - An effect that isn't in `bindings` is a command. If one was under way in a crash, the job gets `Interrupted`, if that's one of
    its answers. Otherwise the job is put aside. `find` can look up what became of it.
  - A question that fails is asked three times in all. Then the job is put aside.
  - `failed()` lists these jobs too, and `retry(id)` starts one again, with `lost`.
  - Cloudflare may end an object while it waits for one request for more than 15 minutes.
- **An object that can't read its state** keeps everything that is sent to it, and looks again every hour or when it starts on a
  new version.
- **An object remembers everyone that ever sent it something,** with the number of their last message.
- An object isn't told when a caller leaves, so a late answer can go to nobody and still count as `Delivered`.
- The state is saved whole, as one value, and Cloudflare allows 8 MB for it. An entry of the log is a value of its own.

## `http`

| Name | What it does |
| --- | --- |
| `Request` | `{ method, url, path, query, headers, body }`. `query` and `headers` are lists of names and values, with the names of headers in lower case. The body is text. |
| `Response` | `{ status: Int, headers: List<(String, String)>, body: String }` |
| `text(body)`, `html(body)`, `json(body)` | A 200 with that content type. `json` takes text that is JSON already. |
| `redirect(location)` | A 303 |
| `status(response, status)` | The same response with another status |
| `header(response, name, value)` | One more header |
| `find(pairs, name)` | The first value of a name: `http.find(request.query, "page")` |

`html` escapes nothing. Whatever a visitor sent has to be escaped before it goes into a page.

## `telos-js/worker`

- `worker(module, effects, options)` is the default export of a Worker. `effects(env, request, context)` is called for each request and gives
  the handlers, as for [`run`](../../docs/embedding.md). `options.entry` names another function than `fetch`.
- **A run that fails is a 500** with the text `Internal error`. What went wrong is in the Worker's log and not in the answer.
- `requestValue` and `responseOf` are the two conversions, for a host of your own.

## `telos-js/worker/build`

- `buildWorker(file, options)` checks `app.telos` and writes `app.telos.js` beside it, with [its types](../../docs/compiled-js.md#types) in `app.telos.d.ts`. Any bundler takes it
  from there. With `watch: true` it does so again whenever one of the program's files is saved.
- `compileFile(file, options)` gives the JavaScript and its types as text, and the files it was made from.
- `entries` names the functions that the host calls, `"rooms.Receive"` for an actor. What they don't use isn't in the module.
- An import is a file under the program's folder, as for the `telos` command. After that come `http`, `actor` and what `modules` has.
- A program with an error throws, with the error as `telos check` shows it.

It needs `artifacts/telos-compiler.wasm`, which `bun scripts/ensure-wasm.ts` fetches for this commit, and not Blood.

## Limits

- The body is read whole and as text, in both directions. There's no streaming and no binary data.
- `telos check app.telos` doesn't find `http` or `actor`, because the command looks for imports only below the file.
