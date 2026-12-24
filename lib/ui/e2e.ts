// Browser smoke test of the task list demo: serves dist/ui (build it first:
// `mise run ui:e2e` does), opens it in headless Chrome and drives it with real
// input events over the DevTools protocol, no test framework or browser package.
// CHROME overrides the browser path; SCREENSHOT=path saves the final page.
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const dist = new URL("../../dist/ui/", import.meta.url).pathname;
const chrome =
  process.env["CHROME"] ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const types: Record<string, string> = {
  html: "text/html; charset=utf-8",
  css: "text/css",
  js: "text/javascript",
  map: "application/json",
  wasm: "application/wasm",
};

if (!existsSync(`${dist}index.html`)) throw new Error("dist/ui is missing: run mise run ui:build");
if (!existsSync(chrome)) throw new Error(`no Chrome at ${chrome}: set CHROME`);

// --- a static server for dist/ui --------------------------------------------------

const server = createServer((req, res) => {
  const path = (req.url ?? "/").split("?")[0] === "/" ? "/index.html" : (req.url ?? "");
  if (path.includes("..") || path.split("/").length !== 2) return void res.writeHead(404).end();
  try {
    const body = readFileSync(`${dist}${path.slice(1)}`);
    res.writeHead(200, {
      "content-type": types[path.split(".").pop() ?? ""] ?? "application/octet-stream",
    });
    res.end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
const address = server.address();
if (address === null || typeof address === "string") throw new Error("no server address");
const origin = `http://127.0.0.1:${address.port}`;

// --- Chrome and a minimal DevTools client -----------------------------------------

const profile = mkdtempSync(join(tmpdir(), "telos-ui-e2e-"));
const browser = spawn(
  chrome,
  [
    "--headless=new",
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--window-size=900,1000",
    // Ubuntu lets no downloaded Chromium set up its sandbox; Playwright leaves it out too.
    ...(process.platform === "linux" ? ["--no-sandbox"] : []),
    "about:blank",
  ],
  { stdio: "ignore" },
);

const portFile = join(profile, "DevToolsActivePort");
for (let i = 0; i < 100 && !existsSync(portFile); i++) await sleep(100);
const [port] = readFileSync(portFile, "utf8").split("\n");
const opened = await fetch(`http://127.0.0.1:${port}/json/new?${origin}/`, { method: "PUT" });
const target: { webSocketDebuggerUrl: string } = await opened.json();

const socket = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  socket.onopen = resolve;
  socket.onerror = reject;
});
let nextId = 1;
/** A DevTools message, as JSON.parse gives it (untyped: each caller states its shape). */
type Message = ReturnType<typeof JSON.parse>;
const pending = new Map<number, (data: Message) => void>();
const problems: Array<string> = [];
socket.onmessage = (message) => {
  const data: Message = JSON.parse(String(message.data));
  if (typeof data.id === "number") {
    pending.get(data.id)?.(data);
    pending.delete(data.id);
  } else if (data.method === "Runtime.exceptionThrown") {
    problems.push(`exception: ${data.params?.exceptionDetails?.text}`);
  } else if (data.method === "Runtime.consoleAPICalled" && data.params?.type === "error") {
    const args: Array<{ value?: unknown }> = data.params.args ?? [];
    problems.push(`console.error: ${JSON.stringify(args.map((a) => a.value))}`);
  }
};
const send = <A = unknown>(method: string, params: object = {}): Promise<A> =>
  new Promise((resolve, reject) => {
    const id = nextId++;
    pending.set(id, (data: Message) => {
      if (data.error === undefined) resolve(data.result);
      else reject(new Error(String(data.error.message)));
    });
    socket.send(JSON.stringify({ id, method, params }));
  });

/** Evaluate `expression` in the page and return its value. */
const page = async <A>(expression: string): Promise<A> => {
  const r = await send<{ result: { value: A }; exceptionDetails?: { text: string } }>(
    "Runtime.evaluate",
    { expression, returnByValue: true, awaitPromise: true },
  );
  if (r.exceptionDetails !== undefined)
    throw new Error(`${expression}: ${r.exceptionDetails.text}`);
  return r.result.value;
};

/** Wait until `expression` is truthy (renders follow events asynchronously). */
const until = async (expression: string, what: string): Promise<void> => {
  for (let i = 0; i < 100; i++) {
    if (await page<boolean>(`!!(${expression})`)) return;
    await sleep(30);
  }
  throw new Error(`timed out waiting for ${what}: ${expression}`);
};

const click = async (selector: string): Promise<void> => {
  const box = await page<{ x: number; y: number } | null>(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)});
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
  })()`);
  if (box === null) throw new Error(`nothing matches ${selector}`);
  for (const type of ["mousePressed", "mouseReleased"])
    await send("Input.dispatchMouseEvent", {
      type,
      x: box.x,
      y: box.y,
      button: "left",
      clickCount: 1,
    });
};

const key = async (name: string, code: string, keyCode: number, text?: string): Promise<void> => {
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    key: name,
    code,
    windowsVirtualKeyCode: keyCode,
    ...(text === undefined ? {} : { text }),
  });
  await send("Input.dispatchKeyEvent", {
    type: "keyUp",
    key: name,
    code,
    windowsVirtualKeyCode: keyCode,
  });
};

/** Type into the focused element one character at a time, as a person would. */
const typeText = async (text: string): Promise<void> => {
  for (const ch of text) await send("Input.insertText", { text: ch });
};

const focusedId = () => page<string>("document.activeElement?.id ?? ''");
const rowTitles = () =>
  page<Array<string>>(
    `[...document.querySelectorAll("li.task")].map(li => (li.classList.contains("done") ? "✓ " : "") + (li.querySelector(".title")?.textContent ?? "(editing)"))`,
  );

const steps: Array<[string, () => Promise<void>]> = [];
const step = (name: string, run: () => Promise<void>) => void steps.push([name, run]);
const expectEqual = (actual: unknown, expected: unknown, what: string) => {
  if (JSON.stringify(actual) !== JSON.stringify(expected))
    throw new Error(`${what}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
};

step("loads the runtime and draws the seeded tasks", async () => {
  await until(`document.querySelectorAll("li.task").length === 3`, "three rows");
  expectEqual(
    await rowTitles(),
    ["✓ Read the Effect UI docs", "Write the view in Telos", "Check focus and labels"],
    "rows",
  );
  expectEqual(
    await page("document.querySelector('#app').getAttribute('aria-busy')"),
    null,
    "aria-busy",
  );
});

step("adds a task typed key by key and submitted with Enter, keeping focus", async () => {
  await click("#new-task-title");
  await typeText("Ship the demo");
  expectEqual(
    await page("document.querySelector('#new-task-title').value"),
    "Ship the demo",
    "field",
  );
  expectEqual(await focusedId(), "new-task-title", "focus while typing");
  await key("Enter", "Enter", 13, "\r");
  await until(`document.querySelectorAll("li.task").length === 4`, "four rows");
  expectEqual((await rowTitles()).at(-1), "Ship the demo", "new row");
  expectEqual(await page("document.querySelector('#new-task-title').value"), "", "cleared field");
  expectEqual(await focusedId(), "new-task-title", "focus after add");
  expectEqual(
    await page("document.querySelector('[role=status]').textContent"),
    "Added “Ship the demo”.",
    "status",
  );
});

step("toggles a task with its checkbox", async () => {
  await click("#task-2-done");
  await until(
    `document.querySelector("#task-2-done").closest("li").classList.contains("done")`,
    "row 2 done",
  );
  await until(`document.querySelector("footer span").textContent === "2 tasks left"`, "count");
});

step("filters with the search field and the state buttons", async () => {
  await click("#task-search");
  await typeText("FOCUS");
  await until(`document.querySelectorAll("li.task").length === 1`, "one match");
  expectEqual(await rowTitles(), ["Check focus and labels"], "search");
  for (let i = 0; i < 5; i++) await key("Backspace", "Backspace", 8);
  await until(`document.querySelectorAll("li.task").length === 4`, "search cleared");
  await click(".segments button:nth-child(3)");
  await until(
    `document.querySelector(".segments button:nth-child(3)").getAttribute("aria-pressed") === "true"`,
    "Done pressed",
  );
  expectEqual(
    await rowTitles(),
    ["✓ Read the Effect UI docs", "✓ Write the view in Telos"],
    "done filter",
  );
  await click(".segments button:nth-child(1)");
  await until(`document.querySelectorAll("li.task").length === 4`, "all again");
});

step("edits in place: focus moves in, Escape restores it to Edit", async () => {
  await click("#task-3-edit");
  await until(`document.activeElement?.id === "task-3-title"`, "focus in edit field");
  await typeText(" now");
  await key("Escape", "Escape", 27);
  await until(`document.activeElement?.id === "task-3-edit"`, "focus back on Edit");
  expectEqual((await rowTitles())[2], "Check focus and labels", "unchanged title");
  await click("#task-3-edit");
  await until(`document.activeElement?.id === "task-3-title"`, "focus in edit field");
  await typeText("!");
  await key("Enter", "Enter", 13, "\r");
  await until(`document.activeElement?.id === "task-3-edit"`, "focus back on Edit after save");
  expectEqual((await rowTitles())[2], "Check focus and labels!", "renamed");
});

step("keeps markup in a title as text", async () => {
  await click("#new-task-title");
  await typeText(`<img src=x onerror="document.title='owned'">`);
  await key("Enter", "Enter", 13, "\r");
  await until(`document.querySelectorAll("li.task").length === 5`, "five rows");
  expectEqual(await page("document.querySelectorAll('img').length"), 0, "img elements");
  expectEqual(await page("document.title"), "Tasks: a Telos UI prototype", "title");
});

step("deletes a task and moves focus to the new-task field", async () => {
  await click(`#task-1-done ~ button.remove`);
  await until(`document.querySelectorAll("li.task").length === 4`, "four rows");
  expectEqual(await focusedId(), "new-task-title", "focus after delete");
});

step("reports no errors", async () => {
  expectEqual(
    await page("document.querySelector('.failure')?.textContent ?? null"),
    null,
    "failure",
  );
  expectEqual(problems, [], "console");
});

let failed = 0;
try {
  await send("Runtime.enable");
  await send("Page.enable");
  await send("Page.navigate", { url: `${origin}/` });
  for (const [name, run] of steps) {
    try {
      await run();
      console.log(`ok   ${name}`);
    } catch (error) {
      failed++;
      console.log(`FAIL ${name}\n     ${error instanceof Error ? error.message : String(error)}`);
      break;
    }
  }
  const shot = process.env["SCREENSHOT"];
  if (shot !== undefined) {
    const { data } = await send<{ data: string }>("Page.captureScreenshot", { format: "png" });
    writeFileSync(shot, Buffer.from(data, "base64"));
  }
} finally {
  socket.close();
  browser.kill();
  server.close();
  await sleep(200);
  rmSync(profile, { recursive: true, force: true });
}
console.log(failed === 0 ? `${steps.length} steps passed` : "browser smoke test failed");
process.exitCode = failed === 0 ? 0 : 1;
