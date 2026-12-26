// Builds the task list demo and serves dist/ui on loopback. Run with: mise run ui:serve
// (PORT picks the port; default 4180). Only files under dist/ui are served.
import { build } from "./build.ts";

const dir = await build();
const port = Number(process.env["PORT"] ?? 4180);

const server = Bun.serve({
  hostname: "127.0.0.1",
  port,
  async fetch(req) {
    const url = new URL(req.url);
    const path = url.pathname === "/" ? "/index.html" : url.pathname;
    if (req.method !== "GET" || path.split("/").length !== 2)
      return new Response("Not found", { status: 404 });
    const file = Bun.file(`${dir}${path.slice(1)}`);
    if (!(await file.exists())) return new Response("Not found", { status: 404 });
    return new Response(file, {
      headers: {
        "cache-control": "no-store",
        "x-content-type-options": "nosniff",
      },
    });
  },
});
console.log(`Telos UI demo: http://${server.hostname}:${server.port}/`);
