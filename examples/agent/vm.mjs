import { readFileSync } from "node:fs";

import { readWasm } from "../../src/wasm/module.node.ts";

const module = new WebAssembly.Module(readWasm());
export function vm() {
  const w = new WebAssembly.Instance(module).exports;
  return (op, payload) => {
    const bytes = Buffer.from(JSON.stringify(payload));
    const ptr = w.telos_input(bytes.length) >>> 0;
    new Uint8Array(w.memory.buffer, ptr, bytes.length).set(bytes);
    const size = w["telos_" + op](bytes.length) >>> 0;
    const result = JSON.parse(
      Buffer.from(w.memory.buffer, w.telos_output() >>> 0, size).toString(),
    );
    if (result.error) throw Error(JSON.stringify(result.error));
    return result.ok;
  };
}

export function compile(v, source) {
  const { graph, pending } = v("graph_begin", { entry: "main" });
  let requests = pending;
  const sources = new Map(v("std", {}).modules.map((m) => [m.path, m.source]));
  sources.set("main", source);
  sources.set("agent", readFileSync(new URL("agent.telos", import.meta.url), "utf8"));
  while (requests.length) {
    const answers = requests.map(({ ticket, kind, specifier, module }) => {
      if (kind === "resolve") return { ticket, module: specifier };
      const text = sources.get(module);
      if (!text) throw Error("Unsupported module " + module);
      return { ticket, origin: module, text };
    });
    requests = v("graph_answer", { graph, answers }).pending;
  }
  return v("graph_link", { graph }).program;
}
