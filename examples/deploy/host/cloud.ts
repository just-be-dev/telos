// A stand-in for Cloudflare, as far as this example goes: the same HTTP API with its state in a folder.
// distilled talks to it as it would to the real one, and nothing here opens a connection.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import * as Effect from "effect/Effect";
import * as HttpClient from "effect/http/HttpClient";
import * as HttpClientRequest from "effect/http/HttpClientRequest";
import * as HttpClientResponse from "effect/http/HttpClientResponse";
import * as Layer from "effect/Layer";

type Bucket = { location: string; storageClass: string; objects: Record<string, string> };
type Script = { bindings: { name: string; bucket_name: string }[]; main: string; public: boolean };
type State = { buckets: Record<string, Bucket>; scripts: Record<string, Script> };

const ACCOUNT = "demo-account";

const ok = (result: unknown) => Response.json({ success: true, errors: [], messages: [], result });
const no = (status: number, code: number, message: string) =>
  Response.json(
    { success: false, errors: [{ code, message }], messages: [], result: null },
    { status },
  );

export class Cloud {
  readonly #dir: string;
  /** Called with each request that changed something, before its answer is given. */
  changed: (request: string) => void = () => {};

  constructor(dir: string) {
    this.#dir = dir;
    mkdirSync(dir, { recursive: true });
  }

  get state(): State {
    const path = `${this.#dir}/cloud.json`;
    return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : { buckets: {}, scripts: {} };
  }

  #save(request: string, state: State) {
    writeFileSync(`${this.#dir}/cloud.json`, JSON.stringify(state, null, 2));
    this.changed(request);
  }

  readonly layer = Layer.succeed(
    HttpClient.HttpClient,
    HttpClient.make((request) =>
      HttpClientRequest.toWeb(request).pipe(
        Effect.flatMap((web) => Effect.promise(() => this.#answer(web))),
        Effect.map((response) => HttpClientResponse.fromWeb(request, response)),
        Effect.orDie,
      ),
    ),
  );

  async #answer(request: Request): Promise<Response> {
    const path = new URL(request.url).pathname.replace(/^\/client\/v4\/accounts\/[^/]+\//, "");
    const [area, kind, name = "", more] = path.split("/");
    const did = `${request.method} ${path}`;
    const state = this.state;
    const { buckets, scripts } = state;

    if (area === "r2" && kind === "buckets") {
      const show = (n: string, b: Bucket) =>
        ok({ name: n, location: b.location, storage_class: b.storageClass });
      if (request.method === "POST") {
        const body: { name: string; locationHint?: string; storageClass?: string } =
          await request.json();
        if (buckets[body.name] !== undefined)
          return no(409, 10004, "The bucket you tried to create already exists");
        const { name: n, locationHint = "weur", storageClass = "Standard" } = body;
        const made = { location: locationHint, storageClass, objects: {} };
        buckets[n] = made;
        this.#save(did, state);
        return show(n, made);
      }
      const bucket = buckets[name];
      if (bucket === undefined) return no(404, 10006, "The specified bucket does not exist.");
      if (request.method === "GET") return show(name, bucket);
      if (request.method === "PATCH") {
        bucket.storageClass = request.headers.get("cf-r2-storage-class") ?? bucket.storageClass;
        this.#save(did, state);
        return show(name, bucket);
      }
      if (request.method === "DELETE") {
        if (Object.keys(bucket.objects).length > 0)
          return no(409, 10008, "The bucket is not empty");
        delete buckets[name];
        this.#save(did, state);
        return ok({});
      }
    }

    if (area === "workers" && kind === "subdomain") return ok({ subdomain: ACCOUNT });

    if (area === "workers" && kind === "scripts") {
      const script = scripts[name];
      if (request.method === "PUT") {
        const form = await request.formData();
        const metadata: { main_module: string; bindings: Script["bindings"] } = JSON.parse(
          await textOf(form.get("metadata")),
        );
        for (const b of metadata.bindings)
          if (buckets[b.bucket_name] === undefined) return no(400, 10085, "R2 bucket not found");
        const dir = `${this.#dir}/${name}`;
        mkdirSync(dir, { recursive: true });
        for (const [, part] of form)
          if (part instanceof File && part.name.endsWith(".mjs"))
            writeFileSync(`${dir}/${part.name}`, await part.text());
        const { bindings, main_module: main } = metadata;
        scripts[name] = { bindings, main, public: script?.public ?? false };
        this.#save(did, state);
        return ok({ id: name, startup_time_ms: 1 });
      }
      if (script === undefined)
        return no(404, 10007, "This Worker does not exist on your account.");
      if (more === "subdomain" && request.method === "POST") {
        script.public = true;
        this.#save(did, state);
        return ok({ enabled: true, previews_enabled: true });
      }
      if (request.method === "DELETE") {
        delete scripts[name];
        this.#save(did, state);
        return ok({ id: name });
      }
    }
    return no(405, 10405, `the stand-in doesn't know ${did}`);
  }

  /** What a visitor of `url` gets. */
  async visit(url: string): Promise<string> {
    const [name = ""] = new URL(url).hostname.split(".");
    const script = this.state.scripts[name];
    if (script === undefined || !script.public) return "nothing is here";
    const env = Object.fromEntries(
      script.bindings.map((b) => [
        b.name,
        {
          get: async (key: string) => {
            const text = this.state.buckets[b.bucket_name]?.objects[key];
            return text === undefined ? null : { text: async () => text };
          },
          put: async (key: string, text: string) => {
            const state = this.state;
            const bucket = state.buckets[b.bucket_name];
            if (bucket === undefined) throw new Error(`no bucket ${b.bucket_name}`);
            bucket.objects[key] = text;
            this.#save(`put ${key}`, state);
          },
        },
      ]),
    );
    const module = await import(pathToFileURL(`${this.#dir}/${name}/${script.main}`).href);
    const response: Response = await module.default.fetch(new Request(url), env);
    return response.text();
  }
}

const textOf = async (part: FormDataEntryValue | null) =>
  part instanceof Blob ? part.text() : (part ?? "");
