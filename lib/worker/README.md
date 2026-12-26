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

Each [actor](../../docs/actors.md) that the program sends messages to, and doesn't give itself, is a
[Durable Object](https://developers.cloudflare.com/durable-objects/):

```telos
fn fetch(request: Request) -> Response requires Room {
    let room = Room(request.path)
    room.Say(request.body)
    http.text(string.join(room.History, "\n"))
}
```

Export a class for it, and bind the class under the actor's name:

```ts
import { worker } from "telos-js/worker";
import { actor } from "telos-js/worker/actors";
import * as app from "./app.telos.js";

export class Room extends actor(app, "Room") {}

export default worker(app);
```

```ts
Cloudflare.Worker("App", { main: "worker.ts", env: { Room: Cloudflare.DurableObject("Room") } });
```

There's one object for each name that the program uses, anywhere in the world, and it handles one message at a time. `state`
and timers are stored together when a message is done, and its answers leave after that. [examples/rooms](../../examples/rooms/README.md)
is a whole Worker.

- `actor(module, name, effects)`: `effects(env, state)` gives what the actor needs besides other actors, as in `worker`.
- A message without an answer keeps the Worker alive until it's done. If it fails, that's in the Worker's log and nowhere else.
- Cloudflare puts an object away when nobody has used it for a while. That drops what's in a `mut`, and `state` comes back with
  the next message.
- Renaming an actor gives it a new class, so what the old one stored needs a migration. Its parameters are its name: change their
  number or types, and the old objects aren't found any more.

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

- `buildWorker(file, options)` checks `app.telos` and writes `app.telos.js` beside it, with its types in `app.telos.d.ts`. Any bundler takes it
  from there. With `watch: true` it does so again whenever one of the program's files is saved.
- `compileFile(file, options)` gives the JavaScript as text, and the files it was made from.
- `entries` names the functions that the host calls. What they don't use isn't in the module.
- An import is a file under the program's folder, as for the `telos` command. After that come `http` and what `modules` has.
- A program with an error throws, with the error as `telos check` shows it.

It needs `artifacts/telos-compiler.wasm`, which `bun scripts/ensure-wasm.ts` fetches for this commit, and not Blood.

## Limits

- The body is read whole and as text, in both directions. There's no streaming and no binary data.
- `telos check app.telos` doesn't find `http`, because the command looks for imports only below the file.
