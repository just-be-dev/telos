// `node examples/conversation/demo.mjs`: the process of a Worker is killed during a tool call, and a plugin gets a new version
// between two messages. It runs in workerd, which is what Cloudflare runs. No network, and a script in place of a model.
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { conversationModules } from "telos-js/agent";
import { buildWorker } from "telos-js/worker/build";
import { serveWorker } from "../../test/support/workerd.ts";

const here = import.meta.dirname;
// Below the root, where a bundler finds "telos-js".
const folder = mkdtempSync(join(here, "../../.conversation-"));

/** Compiles the program with the files in `sources`, and gives a Worker for it. */
const build = async (version, ...sources) => {
  const at = join(folder, version);
  for (const source of sources) cpSync(source, at, { recursive: true });
  const file = join(at, "chat.telos");
  await buildWorker(file, { modules: conversationModules });
  return `import * as app from ${JSON.stringify(`${file}.js`)};
import { chat, serve } from "./examples/conversation/worker.ts";
export { Outside } from "./examples/conversation/worker.ts";
export class Chat extends chat(app) {}
export default serve(app);`;
};

let served;
let shown = 0;
const log = () => {
  const text = served.log();
  process.stdout.write(text.slice(shown).replaceAll(/^(?=.)/gm, "  "));
  shown = text.length;
};
const ask = async (path, body) => {
  const init = body === undefined ? {} : { method: "POST", body };
  return (await served.fetch(path, init)).text();
};
/** Waits until it's somebody's turn. */
const turn = async () => {
  let standing;
  do {
    await sleep(50);
    standing = await ask("/tuesday");
  } while (standing === "It's working.");
  log();
  console.log(`  ${standing}`);
};

try {
  const v1 = await build("v1", here);
  const v2 = await build("v2", here, join(here, "v2"));

  served = await serveWorker(v1, ["Chat", "Outside"]);
  console.log("\nSomebody says: Build it");
  await ask("/tuesday?say=m1", "Build it");
  while (!(await ask("/outside")).includes("make")) await sleep(20);
  log();
  console.log("\nThe process is killed while it waits for `make`, and starts again");
  await served.restart();
  await turn();

  console.log("\nIt starts again with a new to-do list, and somebody says: Ship it");
  await served.restart(v2);
  await ask("/tuesday?say=m2", "Ship it");
  await turn();
  console.log("\nSomebody says yes");
  await ask("/tuesday?approve=6", "");
  await turn();

  console.log("\nWhat happened outside");
  for (const what of JSON.parse(await ask("/outside"))) console.log(`  ${what}`);
} finally {
  await served?.stop();
  rmSync(folder, { recursive: true });
}
