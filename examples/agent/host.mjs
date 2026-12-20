import { isDeepStrictEqual } from "node:util";
import { vm, compile } from "./vm.mjs";
import { variant, str, decode, toJson, hostValue } from "./wire.mjs";

export function build(source) {
  const v = vm();
  const program = compile(v, source);
  const entry = v("contract", { program, entries: ["run_agent"] }).contract;
  return { v, program, entry };
}

function transcript(list) {
  const messages = decode(list);
  return messages.map(({ tag, fields: [first, second, third] }, i) => {
    if (tag === "User") return { role: "user", content: first };
    if (tag === "Assistant") return { role: "assistant", id: first, name: second, args: third };
    return { role: "tool", id: first, name: messages[i - 1].fields[1], result: second };
  });
}

function response(json) {
  const x = JSON.parse(json);
  if (!x || typeof x !== "object" || Array.isArray(x)) throw Error("Invalid response");
  const keys = Object.keys(x);
  if (keys.length === 1 && Object.hasOwn(x, "answer") && typeof x.answer === "string")
    return variant("Response@agent", "Answer", str(x.answer));
  if (
    keys.length !== 3 ||
    !["id", "name", "args"].every((k) => Object.hasOwn(x, k)) ||
    typeof x.id !== "string" ||
    !x.id.trim() ||
    typeof x.name !== "string"
  )
    throw Error("Invalid tool call");
  return variant("Response@agent", "Call", str(x.id), str(x.name), toJson(x.args));
}

// A provider consumes JSON and returns JSON. Scripts can compute their next
// reply from the same transcript that a remote provider would see.
export function scripted(...steps) {
  let index = 0;
  return async (json) => {
    if (index === steps.length) throw Error("Provider script exhausted");
    const step = steps[index++];
    return JSON.stringify(typeof step === "function" ? await step(JSON.parse(json)) : step);
  };
}

export async function run(
  agent,
  { prompt, turns = 20, provider, handlers = {}, journal = [], replay = false, signal },
) {
  if (typeof prompt !== "string" || !Number.isSafeInteger(turns) || turns < 0)
    throw Error("Invalid run parameters");
  const { v, program, entry } = agent;
  const capabilities = entry.entries[0].requires;
  const { execution } = v("start", {
    program,
    entry: "run_agent",
    args: [str(prompt), { t: "int", v: String(turns) }],
    capabilities,
  });
  let cursor = 0;
  async function answer({ effect, op, args }) {
    if (effect === "Model@agent" && op === "Generate") {
      const messages = transcript(args[0]);
      const json = await provider(JSON.stringify({ messages, tools: decode(args[1]) }), { signal });
      return response(json);
    }
    const handler = Object.hasOwn(handlers, effect) && handlers[effect];
    if (!handler || !Object.hasOwn(handler, op))
      throw Error("Missing capability " + effect + "." + op);
    const operation = entry.effects[effect].operations.find((x) => x.name === op);
    return hostValue(operation.answer, await handler[op](...args.map(decode)), entry.types);
  }
  try {
    for (;;) {
      signal?.throwIfAborted();
      const step = v("step", { execution, budget: 1000000 });
      if (step.status === "paused") throw Error("VM step budget exhausted");
      if (step.status === "done") {
        if (cursor !== journal.length) throw Error("Unused journal entries");
        const { tag, fields } = decode(step.value);
        if (tag === "Ok") return { answer: fields[0] };
        const error = fields[0];
        if (error.tag === "TurnLimit@agent") return { error: "TurnLimit" };
        if (error.tag === "DuplicateCall@agent") throw Error("Invalid duplicate call ID");
        if (error.tag === "DecodeError@std/codec")
          throw Error("Invalid request: " + error.fields[0]);
        throw Error(error.tag);
      }
      if (step.status !== "suspended") throw Error("Unexpected status " + step.status);
      const { request, token } = step;
      let value;
      if (replay) {
        const recorded = journal[cursor];
        if (!recorded || !isDeepStrictEqual(recorded.request, request))
          throw Error("Replay diverged at " + cursor);
        value = recorded.value;
      } else {
        if (cursor !== journal.length) throw Error("Recording requires an empty journal");
        value = await answer(request);
      }
      v("complete", { execution, token, answer: value });
      if (!replay) journal.push({ request, value });
      cursor++;
    }
  } finally {
    v("abandon", { execution });
  }
}
