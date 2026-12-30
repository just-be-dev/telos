// Compiles the site: app.telos for the Worker, and islands/ for the browser.
import { fileURLToPath } from "node:url";
import { buildIslands, uiModules } from "telos-js/ui/build";
import { buildWorker } from "telos-js/worker/build";

const folder = fileURLToPath(new URL(".", import.meta.url));

export const build = async (watch = false): Promise<void> => {
  await buildIslands(folder, { out: `${folder}public/islands`, wire: "/ask", watch });
  await buildWorker(`${folder}app.telos`, {
    modules: uiModules,
    entries: ["fetch", "answer"],
    watch,
  });
};
