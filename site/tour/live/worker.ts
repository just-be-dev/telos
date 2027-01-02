// Web worker of the live view: checks one UI program, compiles it and runs it, off the page's thread. The frame that
// started it (./frame.ts) draws, and ends it when its program is replaced or gets stuck.
import type { DomEvent } from "../../../lib/ui/host/nodes.ts";
import { loadEngine } from "../../../repl/load.ts";
import { runLive } from "./program.ts";
import type { FromWorker, ToWorker } from "./protocol.ts";

/** Set by ./build.ts, as in repl/worker.ts. The address of the compiler is relative to this script. */
declare const TELOS_WASM_FILE: string;
declare const TELOS_WASM_SHA256: string;
declare const TELOS_LIBRARIES: ReadonlyArray<readonly [path: string, source: string]>;

const tell = (message: FromWorker): void => self.postMessage(message, {});
const engine = loadEngine(TELOS_WASM_FILE, TELOS_WASM_SHA256, TELOS_LIBRARIES);

let drawn: () => void = () => {};
let happened: (event: DomEvent) => void = () => {};

const run = async (source: string): Promise<void> => {
  const outcome = await runLive(await engine, source, {
    started: () => tell({ type: "started" }),
    render: (nodes) =>
      new Promise((resolve) => {
        drawn = resolve;
        tell({ type: "render", nodes });
      }),
    next: () =>
      new Promise((resolve) => {
        happened = resolve;
        tell({ type: "next" });
      }),
    focus: (id) => tell({ type: "focus", id }),
    report: (event) => tell({ type: "report", event }),
  });
  tell({ type: "ended", outcome });
};

const failed = (error: unknown): void =>
  tell({
    type: "ended",
    outcome: {
      type: "error",
      error: { kind: "internal", message: error instanceof Error ? error.message : String(error) },
    },
  });

self.addEventListener("message", ({ data }: MessageEvent<ToWorker>) => {
  if (data.type === "start") run(data.source).catch(failed);
  else if (data.type === "event") happened(data.event);
  else if (data.type === "drawn") drawn();
  else tell({ type: "pong" });
});

engine.then(() => tell({ type: "loaded" }), failed);
