// Deploys app.telos as a Cloudflare Worker, with a Durable Object for each room.
//
//   bunx alchemy dev examples/rooms/alchemy.run.ts      # on this machine
//   bunx alchemy deploy examples/rooms/alchemy.run.ts   # to your account
import * as Alchemy from "alchemy";
import * as Cloudflare from "@alchemy.run/cloudflare";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import { fileURLToPath } from "node:url";
import { buildWorker } from "telos-js/worker/build";

const path = (name: string) => fileURLToPath(new URL(name, import.meta.url));

const state = Layer.unwrap(
  Effect.gen(function* () {
    const dev = yield* Alchemy.ALCHEMY_DEV.pipe(Effect.orDie);
    return dev ? Alchemy.localState() : Cloudflare.state();
  }),
);

export default Alchemy.Stack(
  "telos-rooms-example",
  { providers: Cloudflare.providers(), state },
  Effect.gen(function* () {
    const watch = yield* Alchemy.ALCHEMY_DEV;
    yield* Effect.promise(() => buildWorker(path("./app.telos"), { watch }));
    const app = yield* Cloudflare.Worker("App", {
      main: path("./worker.ts"),
      env: { Room: Cloudflare.DurableObject("Room") },
      compatibility: { date: "2026-10-04" },
    });
    return { url: app.url };
  }),
);
