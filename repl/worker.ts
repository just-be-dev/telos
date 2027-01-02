// Web worker: checks Telos and compiles it to JavaScript, with the compiler that is built from
// Blood to WebAssembly, and runs that off the page's thread, so a runaway program cannot
// freeze the UI. The page can terminate this worker at any time (Stop, timeout, Reset) and
// start a fresh one.
//
// The worker fetches the module next to itself as soon as it starts, checks its
// SHA-256 against the one this bundle was built with, compiles and instantiates it.
// Messages that arrive meanwhile wait for it, in order. If the module cannot be
// loaded every step answers with that error: there is no other compiler.
import type { Definition, Outcome, ReplEngine } from "./engine.ts";
import { loadEngine } from "./load.ts";
import type { ToWorker } from "./protocol.ts";
import type { Reply } from "./schema.ts";

/** Set by repl/build.ts: the module's file name (beside worker.js) and its SHA-256. */
declare const TELOS_WASM_FILE: string;
declare const TELOS_WASM_SHA256: string;
/** Set by repl/build.ts too: the libraries' import paths and sources (libraries.ts). */
declare const TELOS_LIBRARIES: ReadonlyArray<readonly [path: string, source: string]>;

const engine = loadEngine(TELOS_WASM_FILE, TELOS_WASM_SHA256, TELOS_LIBRARIES);
// Definitions the page restored, so a failed load does not make the page forget them.
let restored: ReadonlyArray<Definition> = [];

const reply = (message: Reply): void => self.postMessage(message, {});

const unavailable = (error: unknown): Outcome => ({
  type: "error",
  error: {
    kind: "internal",
    message: `The Telos compiler (${TELOS_WASM_FILE}) could not be loaded: ${
      error instanceof Error ? error.message : String(error)
    }`,
  },
});

async function handle(repl: ReplEngine, msg: ToWorker): Promise<void> {
  switch (msg.type) {
    case "restore":
      repl.restore(msg.defs);
      return;
    case "submit":
    case "answer":
    case "choose":
    case "cancel": {
      const outcome =
        msg.type === "submit"
          ? await repl.submit(msg.input)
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

// Steps are answered in order: a step starts when the one before it has its outcome.
let before: Promise<void> = Promise.resolve();

self.addEventListener("message", (event) => {
  const msg: ToWorker = event.data;
  if (msg.type === "restore") restored = msg.defs;
  const done = before.then(() =>
    engine.then(
      (repl) => handle(repl, msg),
      (error: unknown) => {
        if (msg.type === "restore") return;
        reply({ id: msg.id, outcome: unavailable(error), defs: restored, pending: false });
      },
    ),
  );
  // The engine makes an outcome of every error. If one gets past it, the page restarts the worker.
  before = done.catch(reportError);
});
