// The Worker around app.telos, which alchemy.run.ts compiles. The host decides what the program's effects do.
import { worker } from "telos-js/worker";
import * as app from "./app.telos.js";

export default worker(app, () => ({
  Clock: { Now: () => new Date().toISOString() },
}));
