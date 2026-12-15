// Web worker: runs the Telos runtime (the Rust runtime compiled to WebAssembly)
// off the page's thread so a runaway program cannot freeze the UI. The page can
// terminate this worker at any time (Stop, timeout, Reset) and start a fresh one.
//
// The worker fetches the module next to itself as soon as it starts, checks its
// SHA-256 against the one this bundle was built with, compiles and instantiates it.
// Messages that arrive meanwhile wait for it, in order. If the module cannot be
// loaded every step answers with that error: there is no other interpreter.
import { ReplEngine, type Definition, type Outcome } from "./engine.ts";
import type { FromWorker, ToWorker } from "./protocol.ts";

/** Set by repl/build.ts: the module's file name (beside worker.js) and its SHA-256. */
declare const TELOS_WASM_FILE: string;
declare const TELOS_WASM_SHA256: string;

const hex = (buffer: ArrayBuffer): string =>
  Array.from(new Uint8Array(buffer), (b) => b.toString(16).padStart(2, "0")).join("");

async function loadEngine(): Promise<ReplEngine> {
  const url = new URL(TELOS_WASM_FILE, self.location.href);
  const response = await fetch(url);
  if (!response.ok) throw new Error(`HTTP ${response.status} for ${url.pathname}`);
  const bytes = await response.arrayBuffer();
  const digest = hex(await crypto.subtle.digest("SHA-256", bytes));
  if (digest !== TELOS_WASM_SHA256) {
    throw new Error(`${url.pathname} is not the module this page was built with`);
  }
  return ReplEngine.fromModule(await WebAssembly.compile(bytes));
}

const engine = loadEngine();
// Definitions the page restored, so a failed load does not make the page forget them.
let restored: ReadonlyArray<Definition> = [];

const reply = (message: FromWorker): void => self.postMessage(message, {});

const unavailable = (error: unknown): Outcome => ({
  type: "error",
  error: {
    kind: "internal",
    message: `The Telos runtime (telos.wasm) could not be loaded: ${
      error instanceof Error ? error.message : String(error)
    }`,
  },
});

function handle(repl: ReplEngine, msg: ToWorker): void {
  switch (msg.type) {
    case "restore":
      repl.restore(msg.defs);
      return;
    case "reset":
      repl.reset();
      return;
    case "submit":
    case "answer":
    case "choose":
    case "cancel": {
      const outcome =
        msg.type === "submit"
          ? repl.submit(msg.input)
          : msg.type === "answer"
            ? repl.answer(msg.text)
            : msg.type === "choose"
              ? repl.choose(msg.index)
              : repl.cancel();
      reply({
        id: msg.id,
        outcome,
        defs: repl.definitions(),
        pending: repl.hasPendingRequest(),
      });
      return;
    }
  }
}

self.addEventListener("message", (event) => {
  const msg: ToWorker = event.data;
  if (msg.type === "restore") restored = msg.defs;
  if (msg.type === "reset") restored = [];
  engine.then(
    (repl) => handle(repl, msg),
    (error: unknown) => {
      if (msg.type === "restore" || msg.type === "reset") return;
      reply({ id: msg.id, outcome: unavailable(error), defs: restored, pending: false });
    },
  );
});
