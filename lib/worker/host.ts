// A Telos program as a Cloudflare Worker ("telos-js/worker"): its entry `fetch` answers requests.
//
//   import * as app from "./app.js"; // buildWorker (telos-js/worker/build) wrote it
//   import { worker } from "telos-js/worker";
//
//   export default worker(app, (env) => ({ Visits: { Count: () => ... } }));
//
// It loads no WebAssembly and uses nothing of Node.

import { compiled, type CompiledModule } from "../../src/compiled.ts";
import { TelosError } from "../../src/errors.ts";
import { Tuple, type Value } from "../../src/values.ts";
import { RecordValue, type HostFunctions } from "../../src/wasm/runtime.ts";
import { actorEffects } from "./messages.ts";

/** What a Worker's `fetch` gets besides the request. */
export interface WorkerContext {
  waitUntil(promise: Promise<unknown>): void;
}

export interface WorkerOptions {
  /** The function that answers, `fetch` unless given. It takes `http`'s Request and gives a Response. */
  readonly entry?: string;
}

const pairs = (entries: Iterable<readonly [string, string]>): Array<Tuple> =>
  Array.from(entries, ([name, value]) => new Tuple([name, value]));

/** `request` as the `Request` of http.telos. The body is read as text. */
export const requestValue = async (request: Request): Promise<RecordValue> => {
  const url = new URL(request.url);
  return new RecordValue({
    method: request.method,
    url: request.url,
    path: url.pathname,
    query: pairs(url.searchParams),
    headers: pairs(request.headers),
    body: await request.text(),
  });
};

/** Statuses whose response may not have a body, not even an empty one. */
const BODILESS = new Set([101, 204, 205, 304]);

/** What the program gave, a `Response` of http.telos, as the Worker's. */
export const responseOf = (value: Value): Response => {
  const fields = value instanceof RecordValue ? value.fields : {};
  const { status, headers, body } = fields;
  if (typeof status !== "bigint" || !Array.isArray(headers) || typeof body !== "string") {
    throw new TelosError(
      "host",
      "Expected a Response: { status: Int, headers: List<(String, String)>, body: String }",
    );
  }
  const out = new Headers();
  for (const pair of headers) {
    const [name, text] = pair instanceof Tuple ? pair.items : [];
    out.append(String(name), String(text));
  }
  const code = Number(status);
  return new Response(BODILESS.has(code) ? null : body, { status: code, headers: out });
};

/**
 * The default export of a Worker. Messages to actors go to the Durable Objects that are bound under their names
 * (telos-js/worker/actors). `effects` answers what the program asks of its host, for each request
 * anew, with what the Worker is bound to. A run that fails is a 500 that says nothing more, and its error is in the Worker's log.
 */
export const worker = <Env = unknown>(
  module: CompiledModule,
  effects: (env: Env, request: Request, context: WorkerContext) => HostFunctions = () => ({}),
  options: WorkerOptions = {},
) => {
  const program = compiled(module);
  const entry = options.entry ?? "fetch";
  return {
    async fetch(request: Request, env: Env, context: WorkerContext): Promise<Response> {
      try {
        // A handler may want the body too, or what else the Worker's own Request has.
        const value = await requestValue(request.clone());
        return responseOf(
          await program.run(entry, [value], {
            ...actorEffects(program, env, context),
            ...effects(env, request, context),
          }),
        );
      } catch (error) {
        console.error(error);
        return new Response("Internal error", { status: 500 });
      }
    },
  };
};
