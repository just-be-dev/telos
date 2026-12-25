# Infrastructure as Telos

[app.telos](app.telos) holds a whole app in one file: a function that runs as a Cloudflare Worker, the bucket it needs,
and the deploy that makes both. It's a prototype, to see how far Telos gets with what [alchemy](https://alchemy.run)
does in TypeScript. It only talks to a stand-in for Cloudflare that keeps its things in a directory.

## Run

Use Node 24 from the repository root, after `mise run build:telos`.

```sh
node examples/deploy/host/main.ts /tmp/demo plan
node examples/deploy/host/main.ts /tmp/demo deploy
node examples/deploy/host/main.ts /tmp/demo visit home   # run the worker
node examples/deploy/host/main.ts /tmp/demo destroy
```

To see it die halfway and pick itself up, end the process right after the cloud made the bucket:

```sh
node examples/deploy/host/main.ts /tmp/demo deploy --die-after "POST r2/buckets"
node examples/deploy/host/main.ts /tmp/demo deploy
```

## What to look for

| File | What it does |
| --- | --- |
| [deploy.telos](deploy.telos) | The engine: plan, deploy, destroy and recovery, for any cloud. |
| [cloudflare.telos](cloudflare.telos) | What a stack can declare, and how a bucket and a worker are made. |
| [cloudflare_api.telos](cloudflare_api.telos) | Generated from [distilled](https://github.com/alchemy-run/distilled) by [generate.ts](generate.ts): seven operations, with their inputs, outputs and errors. |
| [host](host) | Performs the operations with distilled, keeps the state, and builds the worker's code. |
| [alchemy.run.ts](alchemy.run.ts) | The same stack on alchemy's engine and providers instead of deploy.telos. |

- **One stack, two handlers.** `plan` and `deploy` run the same `stack()` and answer `Stack` differently, so they can't
  disagree about what it declares.
- **Values that don't exist yet.** `uploads.name` is a `Later<String>`. Passing it on says what depends on what. Calling
  `read` on it makes a deploy go ahead with what it has so far and carry on with the real value, so a stack can branch
  on it. A plan stops there and says so.
- **Bindings are effects.** `site` requires `Files`, and its type says so. Leave the bucket out, and the deploy stops
  before it makes anything.
- **Dying halfway.** The state gets a row before each call to the cloud, so the next deploy knows what may be there.
  The test in `test/deploy-example.test.ts` ends a deploy at every point where it can die, then deploys again.
- **Only what a worker needs.** `telos compile --js --entry site` leaves the deploy out of the worker's code.

## Limits

- Two kinds of resource, and no lock on the state: one deploy at a time.
- The stand-in answers what Cloudflare's API should. Nothing here has run against the real one.
- `read` can't work in alchemy.run.ts, because alchemy runs the whole stack before it makes anything. That file has
  no test.
