// Programs as Cloudflare Workers: lib/worker, and examples/worker in the runtime that Cloudflare has.

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { UNIT } from "telos-js/wasm";
import { worker } from "telos-js/worker";
import { buildWorker, compileFile } from "telos-js/worker/build";
import { evaluate } from "./support/compiler.ts";
import { serveWorker, type LocalWorker } from "./support/workerd.ts";

const folder = mkdtempSync(join(tmpdir(), "telos-worker-"));
afterAll(() => rmSync(folder, { recursive: true }));

const file = (name: string, text: string): string => {
  const path = join(folder, name);
  writeFileSync(path, text);
  return path;
};

const ECHO = `import http
import http {Request, Response}
import words

effect Notes =
    | Note(text: String) -> ()

fn fetch(request: Request) -> Response requires Notes {
    match request.path {
        "/echo" => http.text("{request.method} {request.body}")
        "/query" => {
            let all = List.length(request.query)
            let first = http.find(request.query, "a") ?? "none"
            http.text("{all} {first}")
        }
        "/agent" => http.text(http.find(request.headers, "x-agent") ?? "none")
        "/away" => http.redirect("/echo")
        "/nothing" => http.text("") |> http.status(204)
        "/cookies" => http.html(words.greeting()) |> http.header("set-cookie", "a=1") |> http.header("set-cookie", "b=2")
        "/odd" => http.text("") |> http.status(1000)
        "/crash" => {
            let half = 1 / List.length(request.query)
            http.text("{half}")
        }
        path => {
            Notes.Note(path)
            http.json("null")
        }
    }
}

fn unused() -> String {
    "never sent"
}
`;

describe("a program as a Worker", () => {
  const notes: Array<string> = [];
  let handler: ReturnType<typeof worker<{ prefix: string }>>;
  const get = (path: string, init?: RequestInit): Promise<Response> =>
    handler.fetch(
      new Request(`https://example.com${path}`, init),
      { prefix: ">" },
      {
        waitUntil: () => {},
      },
    );

  beforeAll(async () => {
    file("words.telos", `pub fn greeting() -> String {\n    "<b>hi</b>"\n}\n`);
    const { code } = await compileFile(file("echo.telos", ECHO), { entries: ["fetch"] });
    expect(code).not.toContain("never sent");
    handler = worker<{ prefix: string }>(await evaluate(code), (env) => ({
      Notes: { Note: (text: string) => (notes.push(env.prefix + text), UNIT) },
    }));
  });

  it("reads the request", async () => {
    const posted = await get("/echo", { method: "POST", body: "héllo" });
    expect(await posted.text()).toBe("POST héllo");
    expect(posted.headers.get("content-type")).toBe("text/plain; charset=utf-8");
    expect(await (await get("/echo")).text()).toBe("GET ");
    expect(await (await get("/query?a=1%202&b=&a=3")).text()).toBe("3 1 2");
    expect(await (await get("/agent", { headers: { "X-Agent": "me" } })).text()).toBe("me");
  });

  it("gives what the program answers", async () => {
    const away = await get("/away");
    expect([away.status, away.headers.get("location")]).toEqual([303, "/echo"]);
    const nothing = await get("/nothing");
    expect([nothing.status, nothing.body]).toEqual([204, null]);
    const cookies = await get("/cookies");
    expect(cookies.headers.getSetCookie()).toEqual(["a=1", "b=2"]);
    expect(await cookies.text()).toBe("<b>hi</b>");
  });

  it("answers its effects with what the Worker is bound to", async () => {
    expect(await (await get("/other")).text()).toBe("null");
    expect(notes).toEqual([">/other"]);
  });

  it("answers a failure with a bare 500 and logs why", async () => {
    const logged: Array<unknown> = [];
    const error = console.error;
    console.error = (...args) => void logged.push(...args);
    try {
      const responses = [await get("/crash"), await get("/odd")];
      expect(responses.map((r) => r.status)).toEqual([500, 500]);
      expect(await Promise.all(responses.map((r) => r.text()))).toEqual(
        Array(2).fill("Internal error"),
      );
    } finally {
      console.error = error;
    }
    expect(String(logged[0])).toMatch(/zero/);
    expect(logged).toHaveLength(2);
  });
});

describe("compiling a Worker", () => {
  it("names the file and the place of an error, and writes nothing", async () => {
    const path = file(
      "wrong.telos",
      `import http\n\nfn fetch(request: http.Request) -> Int {\n    "no"\n}\n`,
    );
    const error = await buildWorker(path).then(
      () => null,
      (e: unknown) => e,
    );
    expect(String(error)).toContain(`${path}:3:40`);
    expect(String(error)).toContain("expected Int, found String");
    expect(() => readFileSync(`${path}.js`)).toThrow();
  });

  it("builds again when a file it imports is saved", async () => {
    const path = file(
      "watched.telos",
      `import part\n\nfn fetch() -> String {\n    part.text()\n}\n`,
    );
    const part = (text: string) =>
      file("part.telos", `pub fn text() -> String {\n    "${text}"\n}\n`);
    part("before");
    await buildWorker(path, { watch: true });
    expect(readFileSync(`${path}.js`, "utf8")).toContain("before");
    // Right away, and an error on the way is only told.
    part("after it");
    await expect
      .poll(() => readFileSync(`${path}.js`, "utf8"), { timeout: 5000 })
      .toContain("after it");
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    writeFileSync(join(folder, "part.telos"), "pub fn text() -> String {");
    await expect.poll(() => logged.mock.calls.length, { timeout: 5000 }).toBe(1);
    part("mended");
    await expect
      .poll(() => readFileSync(`${path}.js`, "utf8"), { timeout: 5000 })
      .toContain("mended");
    expect(logged).toHaveBeenCalledTimes(1);
    logged.mockRestore();
  }, 20_000);

  it("finds imports only below the file, then among the libraries", async () => {
    const path = file(
      "outside.telos",
      `import ../secret as secret\n\nfn fetch() -> Int {\n    1\n}\n`,
    );
    await expect(compileFile(path)).rejects.toThrow(/no file/);
    const own = file("own.telos", `import kit\n\nfn fetch() -> Int {\n    kit.one()\n}\n`);
    await expect(compileFile(own)).rejects.toThrow(/no file/);
    const kit = `pub fn one() -> Int {\n    1\n}\n`;
    const { files } = await compileFile(own, { modules: { kit } });
    expect(files).toEqual([own]);
  });
});

describe("in workerd", () => {
  let served: LocalWorker;
  beforeAll(async () => {
    await buildWorker(fileURLToPath(new URL("../examples/worker/app.telos", import.meta.url)));
    served = await serveWorker(`export { default } from "./examples/worker/worker.ts";`);
  }, 30_000);
  afterAll(() => served?.stop());

  it("runs the example", async () => {
    expect(await (await served.fetch("/")).text()).toBe("Hello from Telos. Try /hello?name=Ada");
    const hello = await (await served.fetch("/hello?name=Ada%20L")).text();
    expect(hello).toMatch(/^Hello Ada L, it's 20\d\d-\d\d-\d\dT/);
    const missing = await served.fetch("/nope");
    expect([missing.status, await missing.text()]).toEqual([404, "There is nothing at /nope"]);
  });
});
