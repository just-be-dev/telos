// Web worker: runs the Telos interpreter off the page's thread so a runaway
// program cannot freeze the UI. The page can terminate this worker at any time
// (Stop, timeout, Reset) and start a fresh one.
import { ReplEngine } from "./engine.ts";
import type { FromWorker, ToWorker } from "./protocol.ts";

const engine = new ReplEngine();
const reply = (message: FromWorker): void => self.postMessage(message, {});

self.addEventListener("message", (event) => {
  const msg: ToWorker = event.data;
  switch (msg.type) {
    case "restore":
      engine.restore(msg.defs);
      return;
    case "reset":
      engine.reset();
      return;
    case "submit":
      reply({
        id: msg.id,
        outcome: engine.submit(msg.input),
        defs: engine.definitions(),
        pending: engine.hasPendingRequest(),
      });
      return;
    case "answer":
      reply({
        id: msg.id,
        outcome: engine.answer(msg.text),
        defs: engine.definitions(),
        pending: engine.hasPendingRequest(),
      });
      return;
    case "cancel":
      reply({
        id: msg.id,
        outcome: engine.cancel(),
        defs: engine.definitions(),
        pending: engine.hasPendingRequest(),
      });
      return;
  }
});
