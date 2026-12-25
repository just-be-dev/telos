// The stack of app.telos on alchemy's engine: each resource that Telos declares becomes alchemy's own, so
// its plan, its state and its providers do the work. deploy.telos then only declares.
//
//   alchemy plan examples/deploy/alchemy.run.ts
import * as Alchemy from "alchemy";
import * as Cloudflare from "@alchemy.run/cloudflare";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import { copyFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { bind, Bundler, Stack } from "./host/bindings/index.ts";
import { plain } from "./host/store.ts";
import { Compiler } from "./host/telos.ts";

const path = (relative: string) => fileURLToPath(new URL(relative, import.meta.url));
const build = path("../../target/deploy");
const compiler = new Compiler(path("./app.telos"), build);

// The props as deploy.telos writes them. A value that doesn't exist yet is `{"$of": [id, field]}`.
const Region = Schema.Literals(["apac", "eeur", "enam", "weur", "wnam", "oc"]);
const Class = Schema.Literals(["Standard", "InfrequentAccess"]);
const Later = Schema.Struct({ $of: Schema.Tuple([Schema.String, Schema.String]) });
const BucketProps = Schema.Struct({
  location: Schema.Array(Region),
  storage_class: Schema.Array(Class),
});
const WorkerProps = Schema.Struct({
  run: Schema.String,
  buckets: Schema.Array(Schema.Tuple([Schema.String, Schema.Struct({ name: Later })])),
});

const makeBucket = (
  id: string,
  { location: [locationHint], storage_class: [storageClass] }: typeof BucketProps.Type,
) =>
  Cloudflare.R2.Bucket(id, {
    ...(locationHint === undefined ? {} : { locationHint }),
    ...(storageClass === undefined ? {} : { storageClass }),
  });
type Bucket = Effect.Success<ReturnType<typeof makeBucket>>;

const makeWorker = (
  id: string,
  props: typeof WorkerProps.Type,
  made: ReadonlyMap<string, Bucket>,
) => {
  copyFileSync(path("./host/worker.mjs"), `${build}/worker.mjs`);
  copyFileSync(`${build}/${props.run}.mjs`, `${build}/program.mjs`);
  writeFileSync(`${build}/entry.mjs`, `export const entry = ${JSON.stringify(props.run)};\n`);
  const env = props.buckets.flatMap(([name, bucket]) => {
    const used = made.get(bucket.name.$of[0]);
    return used === undefined ? [] : [[name, used] as const];
  });
  return Cloudflare.Worker(id, {
    main: `${build}/worker.mjs`,
    env: Object.fromEntries(env),
  });
};
type Worker = Effect.Success<ReturnType<typeof makeWorker>>;

const stack = Effect.gen(function* () {
  const buckets = new Map<string, Bucket>();
  const workers = new Map<string, Worker>();

  const context =
    yield* Effect.context<Effect.Services<ReturnType<typeof makeBucket | typeof makeWorker>>>();
  const Declared = Layer.succeed(Stack, {
    declare_: ({ kind, id, props }) =>
      Effect.gen(function* () {
        if (kind === "bucket") {
          const known = yield* Schema.decodeUnknownEffect(BucketProps)(plain(props));
          buckets.set(id, yield* makeBucket(id, known));
        } else {
          const known = yield* Schema.decodeUnknownEffect(WorkerProps)(plain(props));
          workers.set(id, yield* makeWorker(id, known, buckets));
        }
      }).pipe(Effect.provide(context), Effect.orDie),
    read: (id) => Effect.die(`${id}: alchemy runs the whole stack before it makes anything`),
    broken: (reason) => Effect.die(reason),
  });
  const Bundles = Layer.succeed(Bundler, {
    code: (run) =>
      Effect.map(
        Effect.promise(() => compiler.script(run)),
        ({ hash, requirements }) => ({ hash, needs: requirements }),
      ),
    upload: () => Effect.die("alchemy uploads the code itself"),
  });

  const program = yield* Effect.promise(() => compiler.program(["preview", "up", "down", "stack"]));
  const app = yield* bind(program);
  const last = yield* Effect.provide(app.stack, Layer.merge(Declared, Bundles));
  return { url: last._tag === "Now" ? last._0 : workers.get(last.id)?.url };
}).pipe(Effect.orDie);

export default Alchemy.Stack(
  "demo",
  { providers: Cloudflare.providers(), state: Alchemy.localState() },
  stack,
);
