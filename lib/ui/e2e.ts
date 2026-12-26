// Browser smoke test of the task list demo: serves dist/ui (build it first:
// `mise run ui:e2e` does), opens it in headless Chrome and drives it with real
// input events over the DevTools protocol, no test framework or browser package.
// CHROME overrides the browser path; SCREENSHOT=path saves the final page.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { openChrome } from "../../test/support/chrome.ts";

const dist = new URL("../../dist/ui/", import.meta.url).pathname;
const types: Record<string, string> = {
  html: "text/html; charset=utf-8",
  css: "text/css",
  js: "text/javascript",
  map: "application/json",
  wasm: "application/wasm",
};

if (!existsSync(`${dist}index.html`)) throw new Error("dist/ui is missing: run mise run ui:build");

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

const chrome = await openChrome();
const { page, until, click, key, type: typeText, problems } = chrome;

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
  await chrome.goto(`${origin}/`);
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
    const { data } = await chrome.send<{ data: string }>("Page.captureScreenshot", {
      format: "png",
    });
    writeFileSync(shot, Buffer.from(data, "base64"));
  }
} finally {
  await chrome.close();
  server.close();
}
console.log(failed === 0 ? `${steps.length} steps passed` : "browser smoke test failed");
process.exitCode = failed === 0 ? 0 : 1;
