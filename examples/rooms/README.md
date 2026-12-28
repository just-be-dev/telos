# Chat rooms

[app.telos](app.telos) keeps a chat room under every path. A room is an [actor](../../lib/actor/README.md), and on Cloudflare each one is a
[Durable Object](https://developers.cloudflare.com/durable-objects/) of its own.

```sh
bun install && bun scripts/ensure-wasm.ts         # once
bunx alchemy dev examples/rooms/alchemy.run.ts    # on this machine, no account needed
curl http://localhost:1337/lobby -d 'ada: hi'
curl http://localhost:1337/lobby
```

The rooms run without a Worker too, in the memory of a program, which is [how to test one](../../lib/actor/README.md#running-one).

```sh
bunx alchemy deploy examples/rooms/alchemy.run.ts   # to your Cloudflare account
bunx alchemy destroy examples/rooms/alchemy.run.ts  # and off it again, with every room
```

A deploy makes one Worker on workers.dev with one class of Durable Objects, and the Worker that alchemy keeps its state in,
if the account has none yet. Anyone who has the address can write in any room.

| File | What |
| --- | --- |
| [app.telos](app.telos) | The program: the room, and what each request does |
| [worker.ts](worker.ts) | The Worker, with the class for the rooms |
| [alchemy.run.ts](alchemy.run.ts) | Compiles the program, says what to deploy and binds the class as `Room` |

[lib/worker](../../lib/worker/README.md#actors) has the rest.
