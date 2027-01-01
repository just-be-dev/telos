// Islands (lib/ui): what the build makes of them, what a page has of them, and how they wake up in a browser.
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { text as textOf } from "node:stream/consumers";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { pages, type Manifest } from "telos-js/ui";
import { buildIslands, uiModules } from "telos-js/ui/build";
import { worker } from "telos-js/worker";
import { compileFile } from "telos-js/worker/build";
import { compiled } from "../src/compiled.ts";
import { decoderFor } from "../lib/ui/host/decoders.ts";
import { printProps } from "../lib/ui/host/html.ts";
import { toPlain } from "../lib/ui/host/nodes.ts";
import { memoryModules, RecordValue, TelosWasm, Tuple, UNIT, Variant } from "../src/wasm/index.ts";
import { loadTelosWasm } from "../src/wasm/node.ts";
import { CHROME, openChrome, type Chrome } from "./support/chrome.ts";
import { COMPILER, evaluate } from "./support/compiler.ts";
import { serveWorker, type LocalWorker } from "./support/workerd.ts";

const temporary = mkdtempSync(join(tmpdir(), "telos-islands-test-"));
afterAll(() => rmSync(temporary, { recursive: true }));

/** A folder with `files` in it. */
const folderOf = (name: string, files: Readonly<Record<string, string>>): string => {
  const folder = join(temporary, name);
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(folder, path)), { recursive: true });
    writeFileSync(join(folder, path), text);
  }
  return folder;
};

const button = (start: string, text: string): string => `import ui
import words

pub fn main(${start}) {
    ui.local(1) fn(count) {
        ui.button {
            ui.on_click(count + 1)
            ui.text(${text})
        }
        words.${text.includes("name") ? "first" : "second"}()
    }
}
`;

const WORDS = `import ui {View}
import ui

pub fn first<M>() -> Unit requires View<M> {
    ui.text("only the first")
}

pub fn second<M>() -> Unit requires View<M> {
    ui.text("only the second")
}
`;

const APP = `import http
import http {Request, Response}
import ui
import ui {Page}
import islands/one
import islands/two

fn fetch(request: Request) -> Response requires Page {
    http.html(ui.page({ title: "T", description: "", language: "en", styles: [] }) {
        match request.path {
            "/one" => ui.island("one", one.main, "<\\"&'>")
            "/two" => {
                ui.island_when(.Now, "two", two.main, { count: 3 })
                ui.island_when(.Used, "two", two.main, { count: 4 })
            }
            "/misspelt" => ui.island("three", one.main, "x")
            _ => ui.text("no islands")
        }
    })
}
`;

const SITE = {
  "app.telos": APP,
  "words.telos": WORDS,
  "islands/one.telos": button("name: String", '"{name} {count}"'),
  "islands/two.telos": button("props: { count: Int }", '"two {props.count} {count}"'),
};

describe("the islands of a site", () => {
  const folder = folderOf("site", SITE);
  const out = join(folder, "public/code");
  let manifest: Manifest;
  let get: (path: string) => Promise<Response>;
  const text = (address: string): string => readFileSync(join(folder, "public", address), "utf8");

  beforeAll(async () => {
    manifest = await buildIslands(folder, { out, base: "/code/" });
    const { code } = await compileFile(join(folder, "app.telos"), {
      modules: uiModules,
      entries: ["fetch"],
    });
    const site = worker(await evaluate(code), () => pages(manifest));
    get = (path) => site.fetch(new Request(`https://a.b${path}`), {}, { waitUntil: () => {} });
  }, 30_000);

  it("are a file each, and one that they share", () => {
    expect(readdirSync(out).map((file) => file.replace(/\.\w{8}\./, "."))).toEqual([
      "_start.telos.js",
      "one.telos.js",
      "shared.telos.js",
      "two.telos.js",
    ]);
    const { start, islands } = manifest;
    expect(start).toMatch(/^\/code\/_start\.\w{8}\.telos\.js$/);
    expect(Object.keys(islands)).toEqual(["one", "two"]);
    const [one, two] = [text(islands["one"]?.src ?? ""), text(islands["two"]?.src ?? "")];
    expect(one).toContain("only the first");
    expect(one).not.toContain("only the second");
    expect(two).toContain("only the second");
    const shared = islands["one"]?.needs ?? [];
    expect(shared).toEqual(islands["two"]?.needs);
    expect(shared).toHaveLength(1);
    expect(text(shared[0] ?? "")).not.toMatch(/only the (first|second)/);
    expect(readFileSync(join(folder, "islands.telos.js"), "utf8")).toContain(JSON.stringify(start));
  });

  it("are in the page as the server draws them, with what they're started with", async () => {
    const html = await (await get("/one")).text();
    const one = manifest.islands["one"];
    expect(html).toContain(`<script type="module" src="${manifest.start}"></script></head>`);
    expect(html).toContain(
      `<body><telos-island src="${one?.src}" needs="${one?.needs[0]}" load="seen"` +
        ` props="&quot;&lt;\\&quot;&amp;'&gt;&quot;">` +
        `<button type="button">&lt;&quot;&amp;'&gt; 1</button>only the first</telos-island></body>`,
    );
    expect(html).not.toContain("modulepreload");
  });

  it("can come with the page, and then their files are asked for right away", async () => {
    const html = await (await get("/two")).text();
    const two = manifest.islands["two"];
    for (const file of [two?.src, two?.needs[0]])
      expect(html.split(`<link rel="modulepreload" href="${file}">`)).toHaveLength(2);
    expect(html).toContain(
      `load="now" props="{&quot;count&quot;:3}"><button type="button">two 3 1`,
    );
    expect(html).toContain(`load="used" props="{&quot;count&quot;:4}"`);
  });

  it("cost a page without any nothing", async () => {
    expect(await (await get("/")).text()).toMatch(/<\/title><\/head><body>no islands<\/body>/);
  });

  it("are named in the error for one that isn't there", async () => {
    const error = console.error;
    const logged: Array<unknown> = [];
    console.error = (...args) => void logged.push(...args);
    try {
      expect((await get("/misspelt")).status).toBe(500);
    } finally {
      console.error = error;
    }
    expect(String(logged[0])).toContain("No island is called three. The build found: one, two");
  });

  it("replace those of the last build, and nothing else in the folder", async () => {
    writeFileSync(join(out, "mine.js"), "");
    const before = readdirSync(out);
    // What builds wrote before their files were .telos.js.
    writeFileSync(join(out, "one.0a1b2c3d.js"), "");
    writeFileSync(join(folder, "words.telos"), WORDS.replace("the first", "the 1st"));
    await buildIslands(folder, { out, base: "/code/" });
    const after = readdirSync(out);
    expect(after).toHaveLength(before.length);
    expect(after.filter((file) => !before.includes(file))).toEqual([
      expect.stringMatching(/^one\./),
    ]);
  });

  it.each([
    ["a name that no function can have", { "islands/1st.telos": "" }, /1st\.telos needs a name/],
    ["no props", { "islands/a.telos": "import ui\n\npub fn main() {\n    ()\n}\n" }, /a\.telos/],
    [
      "a function for props",
      { "islands/a.telos": "pub fn main(f: fn(Int) -> Int) {\n    let _ = f(1)\n}\n" },
      /can't take a function from its page/,
    ],
    [
      "an effect that the browser doesn't answer",
      {
        "islands/a.telos":
          "effect Clock =\n    | Now -> Int\n\npub fn main(n: Int) {\n    let _ = Clock.Now + n\n}\n",
      },
      /islands\/a\.telos needs Clock, and the browser only answers Dom, Wire and Wait/,
    ],
    [
      "a question without an address for it",
      {
        "islands/a.telos":
          'import std/json {Null}\nimport std/remote {Wire}\n\npub fn main(n: Int) {\n    let _ = Wire.Call("a.B", Null)\n    let _ = n + 1\n}\n',
      },
      /islands\/a\.telos asks its server, so buildIslands needs to know where/,
    ],
  ])("can't have %s", async (what, files, message) => {
    const folder = folderOf(what.replaceAll(" ", "-"), files);
    await expect(buildIslands(folder, { out: join(folder, "out") })).rejects.toThrow(message);
  });
});

describe("the first drawing of a component", () => {
  it("doesn't wait for an event, and may ask for what it shows", async () => {
    const source = `import ui
import ui {HostNode}

effect Stock =
    | Left(name: String) -> Int

// It never ends.
fn shop(name: String) requires { Stock, ui.Dom } {
    let left = Stock.Left(name)
    ui.local(left) fn(count) {
        ui.button {
            ui.on_click(count - 1)
            ui.text("{count} left")
        }
    }
}

fn shown() -> List<HostNode> requires Stock {
    ui.first_drawing {
        shop("lamps")
    }
}
`;
    const program = (await loadTelosWasm()).loadModulesSync(
      "main",
      memoryModules({ main: source, ...uiModules }),
    );
    const drawn = await program.run("shown", [], { Stock: { Left: () => 3n } });
    const texts = [{ _tag: "HostText", value: "3 left" }];
    expect(toPlain(drawn)).toMatchObject([{ value: { tag: "button", children: texts } }]);
  });
});

describe("the props of an island", () => {
  it("are in the browser what they were on the server", async () => {
    const source = `import std/codec {Codec}
import std/json {Json}

type Tree<A> = Leaf | Fork(left: Tree<A>, value: A, right: Tree<A>)
type Shape = Dot | Circle(Float) | Box(w: Float, h: Float)
type Pair<A> = { first: A, second: A }
type All = {
    whole: Int,
    big: Int,
    text: String,
    yes: Bool,
    part: Float,
    list: List<Int>,
    some: String?,
    none: String?,
    deep: Int??,
    pair: (Int, String),
    tree: Tree<Int>,
    shapes: List<Shape>,
    both: Pair<Shape>,
    odd: { a: Int },
}

fn all() -> All {
    {
        whole: -3, big: 123456789012345678901234567890, text: "\\"é\\n", yes: true, part: 1.5, list: [1, 2],
        some: Some("x"), none: None, deep: Some(None), pair: (1, "b"),
        tree: Fork(Fork(Leaf, 1, Leaf), 2, Leaf), shapes: [Dot, Circle(0.5), Box(1.0, 2.0)],
        both: { first: Dot, second: Circle(2.0) }, odd: { a: 1 },
    }
}

fn written() -> Json {
    encoded(all())
}

fn encoded<A>(value: A) -> Json requires codec: Codec<A> {
    codec.encode(value)
}

fn read(props: All) -> Bool {
    props == all()
}
`;
    const program = TelosWasm.instantiateSync(COMPILER).loadModulesSync(
      "main",
      memoryModules({ main: source }),
    );
    const module = await evaluate(program.compile());
    const { entries, types } = program.contract(["read"]);
    const props = entries[0]?.params[0]?.type;
    if (props === undefined) throw new Error("no props");
    const { functions, expression } = decoderFor(props, types);
    const text = `export default (m) => { ${functions} return ${expression}; };`;
    const decoder = await import(
      /* @vite-ignore */ `data:text/javascript,${encodeURIComponent(text)}`
    );
    const host = { UNIT, RecordValue, Tuple, Variant };
    const json = printProps(await compiled(module).run("written", [], {}));
    expect(await compiled(module).run("read", [decoder.default(host)(JSON.parse(json))], {})).toBe(
      true,
    );
  });
});

const EXAMPLE = fileURLToPath(new URL("../examples/islands/", import.meta.url));

describe("the example", () => {
  let site: LocalWorker;
  /** public/ in front of the Worker, as Cloudflare serves them. */
  let server: Server;
  let origin: string;
  /** How long a script takes to come. */
  let delay = 0;
  /** What the browser has asked, with what lets the answer go. Without it they go at once. */
  let held: Array<Held> | undefined;
  interface Held {
    readonly words: string;
    go(): void;
    /** The browser has cut off the request before there was an answer. */
    cut: boolean;
  }

  beforeAll(async () => {
    const { build } = await import("../examples/islands/build.ts");
    await build();
    site = await serveWorker(`export { default } from "./examples/islands/worker.ts";`);
    server = createServer(async (request, response) => {
      const path = request.url ?? "/";
      if (path === "/ask") {
        const body = await textOf(request);
        await new Promise<void>((go) => {
          if (held === undefined) return go();
          const { words } = JSON.parse(body).arguments;
          const asked: Held = { words, go, cut: false };
          held.push(asked);
          response.on("close", () => (asked.cut = !response.writableEnded));
        });
        const headers = { "content-type": request.headers["content-type"] ?? "" };
        const answer = await site.fetch(path, { method: "POST", headers, body });
        response.writeHead(answer.status, headers);
        response.end(await answer.text());
        return;
      }
      const type = { js: "text/javascript", css: "text/css" }[path.split(".").at(-1) ?? ""];
      if (type === undefined) {
        const page = await site.fetch(path);
        response.writeHead(page.status, { "content-type": page.headers.get("content-type") ?? "" });
        response.end(await page.text());
        return;
      }
      if (type === "text/javascript") await sleep(delay);
      response.writeHead(200, { "content-type": type });
      response.end(readFileSync(join(EXAMPLE, "public", path)));
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    origin = `http://127.0.0.1:${typeof address === "object" ? address?.port : ""}`;
  }, 60_000);
  afterAll(async () => {
    server?.close();
    await site?.stop();
  });

  it("answers with whole pages in workerd", async () => {
    const post = await (await site.fetch("/posts/rye")).text();
    expect(post).toContain("<h1>A rye loaf for the weekend</h1>");
    expect(post).toContain(">12 likes</button></telos-island>");
    expect(post).toContain("<strong>Tomás</strong>");
    expect(await (await site.fetch("/about")).text()).not.toContain("<script");
    expect((await site.fetch("/posts/none")).status).toBe(404);
    const search = await (await site.fetch("/search?words=%22rye%22")).text();
    expect(search).toContain(`props="&quot;\\&quot;rye\\&quot;&quot;"`);
    const ask = (operation: string) =>
      site.fetch("/ask", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ operation, arguments: { words: "RYE" } }),
      });
    expect(await (await ask("finding.Find")).json()).toEqual([
      { slug: "rye", title: "A rye loaf for the weekend" },
    ]);
    expect((await ask("finding.Drop")).status).toBe(400);
  });

  // Only some of the machines that run the checks have a browser.
  describe.skipIf(CHROME === undefined)("in a browser", () => {
    let chrome: Chrome;
    const text = (selector: string) =>
      chrome.page<string>(`document.querySelector(${JSON.stringify(selector)})?.textContent ?? ""`);
    const scripts = () => chrome.requests.filter((address) => address.endsWith(".js"));
    const comments = "document.querySelectorAll('section li').length";
    beforeAll(async () => {
      chrome = await openChrome(390, 700);
    }, 60_000);
    afterAll(() => chrome?.close());

    it("goes on from what the server drew", async () => {
      await chrome.goto(`${origin}/posts/rye`);
      await chrome.page("window.before = document.querySelector('.likes')");
      await chrome.click(".likes");
      await chrome.click(".likes");
      await chrome.until(
        "document.querySelector('.likes').textContent === '14 likes'",
        "two clicks",
      );
      expect(await chrome.page("window.before === document.querySelector('.likes')")).toBe(true);
      expect(
        scripts().map((address) => address.replace(/.*\/|\.\w{8}\./g, " ").trim()),
      ).not.toContain("choose js");
      expect(chrome.problems).toEqual([]);
    });

    it("runs a form with rules, and moves the focus", async () => {
      await chrome.goto(`${origin}/posts/rye`);
      await chrome.click("#comment-by");
      await chrome.type("Ada");
      await chrome.click("form button");
      await chrome.until("document.querySelector('[role=alert]')", "the alert");
      await chrome.until("document.activeElement.id === 'comment-text'", "the focus");
      await chrome.type("Lovely");
      await chrome.key("Enter", "Enter", 13, "\r");
      await chrome.until(`${comments} === 3`, "the comment");
      expect(await text("section li:last-child")).toBe("AdaLovely");
      expect(await chrome.page("document.querySelector('#comment-text').value")).toBe("");
      expect(chrome.problems).toEqual([]);
    });

    it("hears everything that happens at once, as when a password manager fills in a form", async () => {
      await chrome.goto(`${origin}/posts/rye`);
      await chrome.click("#comment-by");
      await chrome.type("A");
      await chrome.until("document.querySelector('#comment-by').value === 'A'", "the program");
      await chrome.page(`(() => {
        for (const [id, text] of [["comment-by", "Ada"], ["comment-text", "Lovely"]]) {
          const field = document.getElementById(id);
          field.value = text;
          field.dispatchEvent(new Event("input", { bubbles: true }));
        }
        document.querySelector("form").requestSubmit();
      })()`);
      await chrome.until(`${comments} === 3`, "the comment");
      expect(await text("section li:last-child")).toBe("AdaLovely");
      expect(chrome.problems).toEqual([]);
    });

    it("opens a dialog with a form of all kinds of fields", async () => {
      await chrome.goto(`${origin}/posts/rye`);
      const open = async () => {
        await chrome.click("#attempt");
        await chrome.until("document.querySelector('dialog:modal')", "the dialog");
      };
      const gone = async () => {
        await chrome.until("document.querySelector('dialog') === null", "the end of it");
        expect(await chrome.page("document.activeElement.id")).toBe("attempt");
      };
      await open();
      expect(await chrome.page("document.activeElement.id")).toBe("attempt-people");
      await chrome.click("dialog [value=no]");
      await chrome.key("Escape", "Escape", 27);
      await gone();
      await open();
      expect(await chrome.page("document.querySelector('dialog [value=yes]').checked")).toBe(true);
      await chrome.page(`(() => {
        const people = document.querySelector("#attempt-people");
        people.value = "a crowd";
        people.dispatchEvent(new Event("change", { bubbles: true }));
      })()`);
      await chrome.click("dialog [value=no]");
      await chrome.click("#attempt-changed");
      await chrome.type("More salt.");
      await chrome.click("dialog [type=submit]");
      await gone();
      expect(await text("#attempt + p")).toBe("I made it for a crowd. Once was enough. More salt.");
      expect(chrome.problems).toEqual([]);
    });

    it("loses nothing that is done before the code is there", async () => {
      delay = 700;
      try {
        await chrome.goto(`${origin}/posts/rye`);
        await chrome.click(".likes");
        await chrome.click(".likes");
        await chrome.click("#comment-by");
        await chrome.type("Ada");
        await chrome.click("#comment-text");
        await chrome.type("Early");
        await chrome.key("Enter", "Enter", 13, "\r");
        expect([await text(".likes"), await chrome.page(comments)]).toEqual(["12 likes", 2]);
        await chrome.until(
          "document.querySelector('.likes').textContent === '14 likes'",
          "the clicks",
        );
        await chrome.until(`${comments} === 3`, "the comment");
        expect(await text("section li:last-child")).toBe("AdaEarly");
        expect(await chrome.page("location.pathname")).toBe("/posts/rye");
        expect(chrome.problems).toEqual([]);
      } finally {
        delay = 0;
      }
    });

    it("keeps the elements of a list that gets shorter, and its links work", async () => {
      await chrome.goto(`${origin}/`);
      const beans = "document.querySelector('a[href$=beans]')";
      await chrome.page(`window.before = ${beans}`);
      await chrome.click("label input");
      await chrome.until("document.querySelectorAll('li').length === 1", "one post");
      expect(await chrome.page(`window.before === ${beans}`)).toBe(true);
      await chrome.click("a[href$=beans]");
      await chrome.until("location.pathname === '/posts/beans'", "the post");
    });

    it("asks the server while somebody types, and shows the answer to what is there now", async () => {
      const hits = "Array.from(document.querySelectorAll('li a'), (a) => a.textContent).join()";
      await chrome.goto(`${origin}/search`);
      await chrome.click("#search");
      await chrome.type("oven");
      await chrome.until(`${hits} === 'Beans without soaking'`, "the post with an oven in it");
      expect(await text("[role=status]")).toBe("");
      await chrome.type("s");
      await chrome.until(
        "document.querySelector('[role=status]').textContent.startsWith('Nothing')",
        "no posts",
      );
      expect(chrome.problems).toEqual([]);
    });

    it("cuts off a request once nobody waits for its answer", async () => {
      const asked = () => held?.map(({ words, cut }) => (cut ? `${words} (cut)` : words));
      const note = "document.querySelector('[role=status]').textContent";
      held = [];
      try {
        // The address says what to look for, which the island asks before anybody touches it.
        await chrome.goto(`${origin}/search?words=vinegar`);
        await expect.poll(() => held?.length).toBe(1);
        await chrome.click("#search");
        await chrome.key("End", "End", 35);
        await chrome.type("!");
        await expect.poll(() => held?.length).toBe(2);
        await expect.poll(asked).toEqual(["vinegar (cut)", "vinegar!"]);
        for (const { go } of held.toReversed()) go();
        await chrome.until(`${note} === 'Nothing has that in it.'`, "the second answer");
        await sleep(100);
        expect(await chrome.page("document.querySelectorAll('li').length")).toBe(0);
        // Empty again before there's an answer.
        await chrome.type("?");
        await expect.poll(() => held?.length).toBe(3);
        await chrome.page(`(() => {
          const box = document.querySelector("#search");
          box.value = "";
          box.dispatchEvent(new Event("input", { bubbles: true }));
        })()`);
        await expect.poll(() => held?.at(-1)?.cut).toBe(true);
        expect(await chrome.page(note)).toBe("");
        // Taken out of the page.
        await chrome.type("oven");
        await expect.poll(() => asked()?.at(-1)).toBe("oven");
        await chrome.page("document.querySelector('telos-island').remove()");
        await expect.poll(() => asked()?.at(-1)).toBe("oven (cut)");
        // Each letter had made way for the next one.
        expect(asked()?.filter((words) => !words.endsWith("(cut)"))).toEqual(["vinegar!"]);
      } finally {
        held = undefined;
      }
      expect(chrome.problems).toEqual([]);
    });

    it("says so if it's offline, or its server takes too long, and goes on after that", async () => {
      const problem =
        "document.querySelector('[role=status]').textContent.startsWith('The kitchen')";
      const network = (offline: boolean) =>
        chrome.send("Network.emulateNetworkConditions", {
          offline,
          latency: 0,
          downloadThroughput: -1,
          uploadThroughput: -1,
        });
      await chrome.goto(`${origin}/search`);
      await chrome.click("#search");
      try {
        await network(true);
        await chrome.type("oven");
        await chrome.until(problem, "that it's offline");
        await network(false);
        await chrome.type("s");
        await chrome.until(
          "document.querySelector('[role=status]').textContent.startsWith('Nothing')",
          "an answer",
        );
        held = [];
        await chrome.type("!");
        await expect.poll(() => held?.length).toBe(1);
        await expect.poll(() => held?.[0]?.cut, { timeout: 15_000 }).toBe(true);
        await chrome.until(problem, "that it takes too long");
      } finally {
        held = undefined;
        await network(false);
      }
      expect(chrome.problems).toEqual([]);
    }, 25_000);

    it("has no code on a page without islands", async () => {
      await chrome.goto(`${origin}/about`);
      expect(await text("main p")).toContain("only HTML");
      expect(scripts()).toEqual([]);
    });
  });
});
