// The sources of lib/agent, for whatever compiles a program that imports them. It reads files, so it's nothing for a Worker.

import { readFileSync } from "node:fs";

const read = (file: string): string => readFileSync(new URL(file, import.meta.url), "utf8");

/** What `import agent` finds. Spread it into `memoryModules`, or serve it from a loader of yours. */
export const agentModules: Readonly<Record<string, string>> = Object.freeze({
  agent: read("agent.telos"),
});

/** The same for `import conversation`, for `buildWorker(file, { modules: conversationModules })`. */
export const conversationModules: Readonly<Record<string, string>> = Object.freeze({
  ...agentModules,
  conversation: read("conversation.telos"),
});
