// Serves the built REPL on loopback only. Run with: bun repl/serve.ts
// It only serves static files from dist/repl; input is never sent to the server.
import { build } from "./build.ts";

const dir = await build();
const port = Number(process.env["PORT"] ?? 4173);
const files = new Map<string, string>([
  ["/", "index.html"],
  ["/index.html", "index.html"],
  ["/style.css", "style.css"],
  ["/main.js", "main.js"],
  ["/main.js.map", "main.js.map"],
  ["/worker.js", "worker.js"],
  ["/worker.js.map", "worker.js.map"],
]);

const server = Bun.serve({
  hostname: "127.0.0.1",
  port,
  fetch(req) {
    const name = files.get(new URL(req.url).pathname);
    if (!name || req.method !== "GET") return new Response("Not found", { status: 404 });
    return new Response(Bun.file(`${dir}${name}`), {
      headers: {
        "cache-control": "no-store",
        "x-content-type-options": "nosniff",
        "content-security-policy":
          "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; connect-src 'none'; base-uri 'none'; form-action 'none'",
      },
    });
  },
});
console.log(`Telos REPL: http://${server.hostname}:${server.port}/`);
