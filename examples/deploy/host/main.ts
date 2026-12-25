// Runs the stack of a Telos file against the stand-in cloud:
//
//   node examples/deploy/host/main.ts DIR plan | deploy | destroy | visit PATH
//
// DIR keeps the cloud and the state between runs. `--file FILE` takes another stack than app.telos, and
// `--die-after "POST r2/buckets"` ends the process right after the cloud did that, before it can say so.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Redacted from "effect/Redacted";
import { fromApiToken } from "@distilled.cloud/cloudflare/Credentials";
import { putScript } from "@distilled.cloud/cloudflare/workers";
import { bind, Bundler, CloudflareError, type App, type Failure } from "./bindings/index.ts";
import type * as Bindings from "./bindings/index.ts";
import { Cloud } from "./cloud.ts";
import { accountId, R2, Workers } from "./distilled.ts";
import { fileState } from "./store.ts";
import { Compiler } from "./telos.ts";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { file: { type: "string" }, "die-after": { type: "string" } },
});
const [dir, command, path = "home"] = positionals;
if (dir === undefined || command === undefined) {
  console.error("usage: main.ts DIR plan | deploy | destroy | visit PATH");
  process.exit(64);
}

const file = resolve(values.file ?? fileURLToPath(new URL("../app.telos", import.meta.url)));
const cloud = new Cloud(resolve(dir));
const compiler = new Compiler(file, resolve(dir, "build"));

cloud.changed = (request) => {
  console.log(`  cloud: ${request}`);
  if (values["die-after"] !== undefined && request.startsWith(values["die-after"])) {
    console.log("  (the process dies here)");
    process.exit(9);
  }
};

const module = (name: string, text: string) =>
  new File([text], name, { type: "application/javascript+module" });

const Bundles = Layer.effect(
  Bundler,
  Effect.gen(function* () {
    const upload = yield* putScript;
    const script = (run: string) => Effect.promise(() => compiler.script(run));
    return {
      code: (run) =>
        Effect.map(script(run), ({ hash, requirements }) => ({ hash, needs: requirements })),
      upload: (scriptName, run, buckets) =>
        Effect.flatMap(script(run), ({ text }) =>
          upload({
            accountId,
            scriptName,
            metadata: {
              mainModule: "worker.mjs",
              compatibilityDate: "2026-12-01",
              bindings: buckets.map(([name, bucketName]) => ({
                type: "r2_bucket" as const,
                name,
                bucketName,
              })),
            },
            files: [
              module("worker.mjs", readFileSync(new URL("./worker.mjs", import.meta.url), "utf8")),
              module("entry.mjs", `export const entry = ${JSON.stringify(run)};\n`),
              module("program.mjs", text),
            ],
          }),
        ).pipe(
          Effect.asVoid,
          Effect.mapError((e) => new CloudflareError({ message: `${e._tag}: ${e.message}` })),
        ),
    };
  }),
);

const signs = {
  Create: "+ create",
  Finish: "+ finish",
  Change: "~ update",
  Swap: "! replace",
  Remove: "- delete",
  Keep: "= keep",
  Depends: "? depends on the above",
} as const;

type Failed =
  | { readonly failures: ReadonlyArray<Failure> }
  | { readonly reason: string }
  | { readonly message: string };

const run = <A, E extends Failed>(
  use: (app: App) => Effect.Effect<A, E, Bindings.R2 | Bindings.Workers | Bindings.State | Bundler>,
) =>
  Effect.gen(function* () {
    const program = yield* Effect.promise(() =>
      compiler.program(["preview", "up", "down", "stack"]),
    );
    return yield* use(yield* bind(program));
  }).pipe(
    Effect.provide(
      Layer.mergeAll(R2, Workers, Bundles, fileState(`${resolve(dir)}/state.json`)).pipe(
        Layer.provide(
          Layer.merge(cloud.layer, fromApiToken({ apiToken: Redacted.make("not-a-real-token") })),
        ),
      ),
    ),
    Effect.match({
      onSuccess: (value) => ({ value, status: 0 }),
      onFailure: (error) => {
        const reason = "reason" in error ? error.reason : String(error);
        const failures = "failures" in error ? error.failures : [{ id: command, reason }];
        for (const f of failures) console.log(`  failed: ${f.id}: ${f.reason}`);
        return { value: undefined, status: 1 };
      },
    }),
    Effect.runPromise,
  );

switch (command) {
  case "plan": {
    const { value, status } = await run((app) => app.preview);
    for (const step of value?.steps ?? [])
      console.log(`  ${signs[step.action._tag]}  ${step.kind} ${step.id}`);
    if (value !== undefined && Option.isSome(value.until))
      console.log(`  ... the rest is decided once ${value.until.value} is known`);
    process.exitCode = status;
    break;
  }
  case "deploy": {
    const { value, status } = await run((app) => app.up);
    if (value !== undefined) console.log(`  ${value}`);
    process.exitCode = status;
    break;
  }
  case "destroy":
    process.exitCode = (await run((app) => app.down)).status;
    break;
  case "visit": {
    const [name] = Object.keys(cloud.state.scripts);
    console.log(`  ${await cloud.visit(`https://${name}.demo-account.workers.dev/${path}`)}`);
    break;
  }
}
