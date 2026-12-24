// Deploys the static Telos REPL (dist/repl) as an assets-only Cloudflare Worker.
// The Projects runner does `bun install --frozen-lockfile` then
// `bunx alchemy deploy --stage <STAGE>`; Alchemy runs the build command itself.
import * as Alchemy from "alchemy";
import * as Cloudflare from "@alchemy.run/cloudflare";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import { deployConfig } from "./deploy/config.ts";

const { name, placement } = deployConfig(process.env);

const state = Layer.unwrap(
  Effect.gen(function* () {
    const dev = yield* Alchemy.ALCHEMY_DEV.pipe(Effect.orDie);
    return dev ? Alchemy.localState() : Cloudflare.state();
  }),
);

export default Alchemy.Stack(
  name,
  { providers: Cloudflare.providers(), state },
  Effect.gen(function* () {
    const site = yield* Cloudflare.Website.StaticSite("Repl", {
      command: "bun run build",
      outdir: "dist",
      compatibility: { date: "2026-10-04" },
      // Headers come from dist/_headers (source: repl/_headers). The build checks
      // the generated artifacts/telos-compiler.wasm is current: the runner has no Blood.
      ...placement,
    });
    return { url: site.url };
  }),
);
