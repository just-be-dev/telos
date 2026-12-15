// Serves the built site (landing page at /, REPL at /repl/) on loopback only.
// Run with: bun repl/serve.ts. It only serves files under dist/; input never
// reaches the server. Headers mirror repl/_headers, which Cloudflare applies.
import { Effect } from "effect";
import { buildSite } from "../site/build.ts";

const dir = await Effect.runPromise(buildSite());
const port = Number(process.env["PORT"] ?? 4173);
const types: Record<string, string> = {
  html: "text/html; charset=utf-8",
  css: "text/css",
  js: "text/javascript",
  map: "application/json",
  woff2: "font/woff2",
};

const resolve = (pathname: string): string | undefined => {
  if (pathname.includes("..") || pathname.includes("\\")) return undefined;
  if (pathname === "/repl") return "/repl/";
  const path = pathname.endsWith("/") ? `${pathname}index.html` : pathname;
  return path.endsWith("_headers") ? undefined : path;
};

const server = Bun.serve({
  hostname: "127.0.0.1",
  port,
  async fetch(req) {
    const url = new URL(req.url);
    if (url.pathname === "/repl") return Response.redirect(`${url.origin}/repl/`, 301);
    const path = resolve(url.pathname);
    if (path === undefined || req.method !== "GET")
      return new Response("Not found", { status: 404 });
    const file = Bun.file(`${dir}${path.slice(1)}`);
    if (!(await file.exists())) return new Response("Not found", { status: 404 });
    return new Response(file, {
      headers: {
        "content-type": types[path.split(".").pop() ?? ""] ?? "application/octet-stream",
        "cache-control": "no-store",
        "x-content-type-options": "nosniff",
        "content-security-policy":
          "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; font-src 'self'; connect-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
      },
    });
  },
});
console.log(`Telos: http://${server.hostname}:${server.port}/  (REPL at /repl/)`);
