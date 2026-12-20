import { createInterface } from "node:readline/promises";
import {
  coding,
  research,
  calendar,
  team,
  withWorkspace,
  library,
  agenda,
  specialists,
} from "./environments.mjs";
import { run, scripted } from "./host.mjs";

const [mode] = process.argv.slice(2);
const call = (id, name, args = {}) => ({ id: String(id), name, args });
const last = ({ messages }) => messages.at(-1).result;
async function demo(agent, prompt, handlers, provider) {
  const journal = [];
  const result = await run(agent, {
    prompt,
    handlers,
    journal,
    provider: async (json) => {
      const history = JSON.parse(json).messages;
      if (history.length > 1)
        console.log("  ", history.at(-1).name, "→", JSON.stringify(history.at(-1).result));
      return provider(json);
    },
  });
  console.log(prompt, "→", result.answer ?? result.error);
  const replay = await run(agent, { prompt, replay: true, journal });
  if (JSON.stringify(result) !== JSON.stringify(replay)) throw Error("Replay mismatch");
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
      (state) => call(3, "Read", { path: last(state)[0] }),
      call(4, "Execute", { command: "ls" }),
      (state) => ({ answer: "Wrote and read note.txt. Directory listing: " + last(state) }),
    ),
  ),
);

const docs = { guide: "Model.Generate suspends until the provider answers." };
const reader = () =>
  scripted(
    call(1, "Lookup", { query: "suspends" }),
    (state) => call(2, "Fetch", { id: last(state)[0] }),
    (state) => ({ answer: last(state).Found[1] }),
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
    (state) => ({ answer: last(state) + " meeting scheduled." }),
  ),
);
await demo(
  team(),
  "Delegate the lookup",
  specialists(docs, reader),
  scripted(call(1, "ResearchTopic", { question: "When does inference resume?" }), (state) => ({
    answer: last(state),
  })),
);
