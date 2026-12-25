import { createInterface } from "node:readline/promises";
import { MemoryStore } from "../../src/journal/index.ts";
import {
  agenda,
  calendar,
  coding,
  library,
  research,
  team,
  withWorkspace,
} from "./environments.mjs";
import { replay, run, scripted } from "./host.mjs";

const [mode] = process.argv.slice(2);
const call = (id, tool, args = {}) => ({ calls: [{ id: String(id), tool, arguments: args }] });
const last = ({ messages }) => messages.at(-1).answer;

async function demo(agent, prompt, handlers, model) {
  const store = new MemoryStore();
  const result = await run(agent, {
    prompt,
    handlers,
    store,
    model: async (request) => {
      const { messages, instructions } = request;
      if (messages.length > 1) console.log("  ", instructions, "→", JSON.stringify(last(request)));
      return model(request);
    },
  });
  console.log(prompt, "→", result.answer ?? result.error);
  const again = await replay(agent, store);
  if (JSON.stringify(result) !== JSON.stringify(again)) throw Error("Replay mismatch");
}

async function approve(command) {
  if (mode !== "--ask") return false;
  const input = createInterface({ input: process.stdin, output: process.stdout });
  try {
    return (await input.question("Allow " + command + "? [y/N] ")).trim() === "y";
  } finally {
    input.close();
  }
}

await withWorkspace(approve, (handlers) =>
  demo(
    coding(),
    "Write a note and check the directory",
    handlers,
    scripted(
      call(1, "Write", { path: "note.txt", content: "Telos uses scoped handlers." }),
      call(2, "Search", { query: "Telos" }),
      (request) => call(3, "Read", { path: last(request)[0] }),
      call(4, "Execute", { command: "ls" }),
      (request) => ({ text: "Wrote and read note.txt. Directory listing: " + last(request) }),
    ),
  ),
);

const docs = { guide: "Generate suspends until the model answers." };
const reader = () =>
  scripted(
    call(1, "Lookup", { query: "suspends" }),
    (request) => call(2, "Fetch", { id: last(request)[0] }),
    (request) => ({ text: last(request).Found[1] }),
  );
await demo(research(), "When does inference resume?", library(docs), reader());

const date = "2027-01-08";
await demo(
  calendar(),
  "Schedule a design review",
  agenda(),
  scripted(
    call(1, "Schedule", { event: { Meeting: [date, "Design review"] } }),
    call(2, "Events", { date }),
    call(3, "Count"),
    (request) => ({ text: last(request) + " meeting scheduled." }),
  ),
);

// The lead and the researcher ask the same model, and their instructions tell them apart.
const lead = scripted(
  call(1, "ResearchTopic", { question: "When does inference resume?" }),
  (request) => ({ text: last(request) }),
);
const researcher = reader();
await demo(team(), "Delegate the lookup", library(docs, "research"), (request) =>
  request.instructions === "You lead a team." ? lead(request) : researcher(request),
);
