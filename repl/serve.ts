// Serves the built site (landing page at /, REPL at /repl/) on loopback only.
// Run with: bun repl/serve.ts. It only serves files under dist/; input never
// reaches the server. Headers are repl/_headers applied the way Cloudflare does
// (repl/headers.ts), except that nothing is cached.
import { Effect } from "effect";
import { readFileSync } from "node:fs";
import { buildSite } from "../site/build.ts";
import { headersFor, parseHeaders } from "./headers.ts";

const dir = await Effect.runPromise(buildSite());
const rules = parseHeaders(readFileSync(`${dir}_headers`, "utf8"));
const port = Number(process.env["PORT"] ?? 4173);
const types: Record<string, string> = {
  html: "text/html; charset=utf-8",
  css: "text/css",
  svg: "image/svg+xml",
  png: "image/png",
  js: "text/javascript",
  map: "application/json",
  woff2: "font/woff2",
  wasm: "application/wasm",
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
        ...headersFor(rules, url.pathname),
        "content-type": types[path.split(".").pop() ?? ""] ?? "application/octet-stream",
        "cache-control": "no-store",
      },
    });
  },
});
console.log(`Telos: http://${server.hostname}:${server.port}/  (REPL at /repl/)`);
