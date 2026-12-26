// One worker on the conversation in a folder: `node worker.mjs FOLDER VERSION [--tell ID TEXT] [--approve]`.
// demo.mjs starts it, and loses one.
import { appendFileSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { Conversation } from "../../lib/agent/conversation.ts";
import { MODEL, modelHost } from "../../lib/agent/host.ts";
import { durable } from "../../src/journal/index.ts";
import { FolderStore } from "../../src/journal/node.ts";
import { ok } from "../../src/values.ts";

const [folder, version, ...rest] = process.argv.slice(2);
const load = async (v) =>
  durable(await import(pathToFileURL(join(folder, v, "chat.telos.js")).href));
const say = (who, what) => console.log(`  ${who.padEnd(8)} ${what}`);

// A script in place of a model. It gets what a real one would, and knows only that.
const script = [
  {
    calls: [
      { id: "1", tool: "Plan", arguments: { item: "build" } },
      { id: "2", tool: "Plan", arguments: { item: "deploy" } },
      { id: "3", tool: "Run", arguments: { command: "make" } },
    ],
  },
  { calls: [{ id: "4", tool: "Run", arguments: { command: "make status" } }] },
  { text: "It was cut short, but the build is there." },
  {
    calls: [
      { id: "5", tool: "Finish", arguments: { item: "build" } },
      { id: "6", tool: "Deploy", arguments: { version: "7" } },
    ],
  },
  { text: "Version 7 is out." },
];
const generate = ({ instructions, messages }) => {
  const heard = messages.filter(({ role }) => role === "tool").map(({ answer }) => answer);
  say("sees", JSON.stringify([instructions.split("\n\n")[1], ...heard.slice(-2)]));
  const reply = script[messages.filter(({ role }) => role === "assistant").length];
  say(
    "model",
    reply.text ??
      reply.calls.map(({ tool, arguments: a }) => `${tool} ${Object.values(a)}`).join(", "),
  );
  return reply;
};

// What really happened outside. A worker can't take that back.
const world = join(folder, "world.txt");
const act = (what) => {
  appendFileSync(world, `${what}\n`);
  say("tool", what);
  return ok(`did ${what}`);
};

const conversation = new Conversation({
  stores: (name) => new FolderStore(join(folder, "conversation", name)),
  program: await load(version),
  older: version === "v2" ? [await load("v1")] : [],
  bindings: {
    [MODEL]: { version: "v1", class: "observation" },
    "Files@shell": { version: "v1", class: "observation" },
  },
  host: {
    ...modelHost(generate),
    "Files@shell": { Read: (path) => readFileSync(join(folder, path), "utf8") },
    "Shell@shell": {
      Run: (command) => {
        const answer = act(command);
        // The command is done, and nobody has written down its answer.
        if (command === process.env.LOSE_AFTER) process.kill(process.pid, "SIGKILL");
        return answer;
      },
      Deploy: (name) => act(`deploy ${name}`),
    },
  },
});

if (rest[0] === "--tell") await conversation.tell({ id: rest[1], text: rest[2] });
let standing = await conversation.go();
if (standing.status === "waiting" && rest.includes("--approve")) {
  await conversation.settle(standing.operations[0].id, true);
  standing = await conversation.go();
}
say("now", standing.reason ?? standing.status);
