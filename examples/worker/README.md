# A Worker

[app.telos](app.telos) answers HTTP requests on Cloudflare Workers.

```sh
bun install && bun scripts/ensure-wasm.ts          # once
bunx alchemy dev examples/worker/alchemy.run.ts    # on this machine, no account needed
curl 'http://localhost:1337/hello?name=Ada'
```

Save `app.telos`, and the running Worker changes with it.

```sh
bunx alchemy deploy examples/worker/alchemy.run.ts   # to your Cloudflare account
bunx alchemy destroy examples/worker/alchemy.run.ts  # and off it again
```

A deploy makes one Worker on workers.dev, and the Worker that alchemy keeps its state in, if the account has none yet.

| File | What |
| --- | --- |
| [app.telos](app.telos) | The program. Its type says that it needs a `Clock`. |
| [worker.ts](worker.ts) | The Worker: what the program's effects do here |
| [alchemy.run.ts](alchemy.run.ts) | Compiles the program and says what to deploy |

[lib/worker](../../lib/worker/README.md) has the library.
