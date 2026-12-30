// The Worker around chat.telos. A conversation is an object of the class `Chat`.
import { DurableObject } from "cloudflare:workers";
import type { ModelReply, ModelRequest } from "telos-js/agent";
import { CONVERSATION, conversationHost } from "telos-js/agent/conversation";
import type { CompiledModule } from "telos-js/compiled";
import { ok } from "telos-js/wasm";
import { worker } from "telos-js/worker";
import { actor, places } from "telos-js/worker/actors";

/** A script in place of a model. It gets what a real one would, and knows only that. */
const SCRIPT: ReadonlyArray<ModelReply> = [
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
const generate = ({ instructions, messages }: ModelRequest): ModelReply => {
  const heard = messages.flatMap((m) => (m.role === "tool" && "answer" in m ? [m.answer] : []));
  console.log("sees ", JSON.stringify([instructions.split("\n\n")[1], ...heard.slice(-2)]));
  const reply = SCRIPT[messages.filter(({ role }) => role === "assistant").length] ?? {};
  const calls = reply.calls?.map((call) => `${call.tool} ${JSON.stringify(call.arguments)}`);
  console.log("model", reply.text ?? calls?.join(", "));
  return reply;
};

/** What the tools reach. A Worker can't take back what it did there. */
export class Outside extends DurableObject {
  async does(what: string): Promise<string> {
    console.log("tool ", what);
    this.ctx.storage.kv.put(`${Date.now()} ${what}`, what);
    await this.ctx.storage.sync();
    return `did ${what}`;
  }
  async did(): Promise<ReadonlyArray<string>> {
    return Array.from(this.ctx.storage.kv.list<string>(), ([, what]) => what);
  }
}

interface Env {
  readonly Outside: {
    getByName(name: string): {
      does(what: string): Promise<string>;
      did(): Promise<ReadonlyArray<string>>;
    };
  };
}

const again = { version: "v1", class: "observation" } as const;

export const chat = (app: CompiledModule) =>
  actor<Env>(
    app,
    "chat_object",
    (env) => {
      const outside = env.Outside.getByName("");
      return {
        ...conversationHost(generate),
        "Files@shell": { Read: (path: string) => `There's nothing in ${path}.` },
        "Shell@shell": {
          Run: async (command: string) => {
            const answer = await outside.does(command);
            // Time for demo.mjs to end the process before anybody has the answer.
            if (command === "make") await new Promise((resolve) => setTimeout(resolve, 1000));
            return ok(answer);
          },
          Deploy: async (version: string) => ok(await outside.does(`deploy ${version}`)),
        },
      };
    },
    { work: "chat_work", bindings: { ...CONVERSATION, "Files@shell": again } },
  );

/** `/outside` has what the tools did. Everything else is a conversation. */
export const serve = (app: CompiledModule) => {
  const program = worker<Env>(app, places);
  return {
    fetch: async (request: Request, env: Env, context: never): Promise<Response> =>
      new URL(request.url).pathname === "/outside"
        ? Response.json(await env.Outside.getByName("").did())
        : program.fetch(request, env, context),
  };
};
