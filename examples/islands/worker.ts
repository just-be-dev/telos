// The Worker around app.telos: `pages` draws its pages as HTML, and what the islands ask goes to its `answer`.
import { compiled } from "telos-js/compiled";
import { wireHandler } from "telos-js/remote";
import { pages } from "telos-js/ui";
import { worker, type WorkerContext } from "telos-js/worker";
import * as app from "./app.telos.js";
import { manifest } from "./islands.telos.js";

const site = worker(app, () => pages(manifest));
const program = compiled(app);
const ask = wireHandler((operation, args) => program.run("answer", [operation, args], {}));

export default {
  fetch: (request: Request, env: unknown, context: WorkerContext): Promise<Response> =>
    new URL(request.url).pathname === "/ask" ? ask(request) : site.fetch(request, env, context),
};
