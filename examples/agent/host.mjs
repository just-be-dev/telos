import { createHash } from "node:crypto";
import { agentModules, MODEL, modelHost } from "../../lib/agent/index.ts";
import { durable, DurableRun, MemoryStore } from "../../src/journal/index.ts";
import { memoryModules } from "../../src/wasm/index.ts";
import { loadTelosWasm } from "../../src/wasm/node.ts";

const telos = await loadTelosWasm();

/** The agent in `sources`, whose entry is `main`. */
export function build(sources) {
  const modules = { ...sources, ...agentModules };
  const program = telos.loadModulesSync("main", memoryModules(modules));
  // A journal is only good for the program that wrote it.
  const source = createHash("sha256").update(JSON.stringify(modules)).digest("hex");
  return durable(program, { source });
}

// Scripts can compute their next reply from the same request that a real model would get.
export function scripted(...steps) {
  let index = 0;
  return async (request) => {
    if (index === steps.length) throw Error("Model script exhausted");
    const step = steps[index++];
    return typeof step === "function" ? await step(request) : step;
  };
}

const bindingsOf = (agent) =>
  Object.fromEntries(
    agent.program
      .signature("run_agent")
      .requirements.map((effect) => [
        effect,
        { version: "v1", class: effect === MODEL ? "observation" : "command" },
      ]),
  );

/**
 * Runs an agent to its end. `store` keeps the journal: with one that has records already, the run
 * goes on from there, and `prompt` and `turns` are the ones it started with.
 */
export async function run(agent, options) {
  const { prompt, turns = 20, model, handlers = {}, store = new MemoryStore(), signal } = options;
  const hosts = { ...modelHost(model), ...handlers };
  const bindings = bindingsOf(agent);
  const started = (await store.records()).length > 0;
  const execution = started
    ? await DurableRun.recover(agent, store, { bindings })
    : await DurableRun.start(agent, store, {
        run: "agent",
        entry: "run_agent",
        args: [prompt, BigInt(turns)],
        bindings,
      });
  while (execution.status.status === "waiting") {
    const { effect, op, args, correlation } = execution.status.operation;
    const handler = Object.hasOwn(hosts, effect) ? hosts[effect][op] : undefined;
    if (handler === undefined) throw Error(`Missing capability ${effect}.${op}`);
    signal?.throwIfAborted();
    await execution.beginDispatch(correlation);
    const answer = await handler(...args);
    signal?.throwIfAborted();
    await execution.answer(correlation, answer);
  }
  return result(execution.status);
}

/** Runs a finished journal again and checks every record, without asking anything. */
export async function replay(agent, store) {
  const bindings = bindingsOf(agent);
  return result((await DurableRun.verify(agent, store, { bindings })).status);
}

function result(status) {
  if (status.outcome !== "done") throw Error(status.message ?? status.outcome);
  const [value] = status.value.fields;
  return status.value.tag === "Ok" ? { answer: value } : { error: String(value.fields[0]) };
}
