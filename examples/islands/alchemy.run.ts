// Deploys the site: a Cloudflare Worker for the pages, with public/ served in front of it.
//
//   bunx alchemy dev examples/islands/alchemy.run.ts      # on this machine
//   bunx alchemy deploy examples/islands/alchemy.run.ts   # to your account
import * as Alchemy from "alchemy";
import * as Cloudflare from "@alchemy.run/cloudflare";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import { fileURLToPath } from "node:url";
import { build } from "./build.ts";

const path = (name: string) => fileURLToPath(new URL(name, import.meta.url));

const state = Layer.unwrap(
  Effect.gen(function* () {
    const dev = yield* Alchemy.ALCHEMY_DEV.pipe(Effect.orDie);
    return dev ? Alchemy.localState() : Cloudflare.state();
  }),
);

export default Alchemy.Stack(
  "telos-islands-example",
  { providers: Cloudflare.providers(), state },
  Effect.gen(function* () {
    const watch = yield* Alchemy.ALCHEMY_DEV;
    yield* Effect.promise(() => build(watch));
    const site = yield* Cloudflare.Worker("Site", {
      main: path("./worker.ts"),
      assets: path("./public"),
      compatibility: { date: "2026-10-04" },
    });
    return { url: site.url };
  }),
);
