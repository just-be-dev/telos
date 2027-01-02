// repl/_headers: the page may not fetch or compile code; only the worker script
// gets connect-src 'self', 'wasm-unsafe-eval' and blob: scripts; nothing gets 'unsafe-eval'.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { headersFor, parseHeaders } from "../repl/headers.ts";
import { SOCIAL_IMAGE } from "../site/social.ts";

const rules = parseHeaders(readFileSync(new URL("../repl/_headers", import.meta.url), "utf8"));
const csp = (path: string): Map<string, string> => {
  const value = headersFor(rules, path)["content-security-policy"];
  if (value === undefined) throw new Error(`no CSP for ${path}`);
  // One policy: a second one joined with ", " would be enforced as well.
  expect(value).not.toContain(",");
  return new Map(
    value.split(";").map((d) => {
      const [name = "", ...rest] = d.trim().split(/\s+/);
      return [name, rest.join(" ")];
    }),
  );
};

describe("repl/_headers", () => {
  it("locks the pages down: no network, no eval of any kind", () => {
    for (const path of ["/", "/repl/", "/repl/main.js", "/repl/index.html"]) {
      const p = csp(path);
      expect(p.get("default-src")).toBe("'none'");
      expect(p.get("script-src")).toBe("'self'");
      expect(p.get("img-src")).toBe("'self'");
      expect(p.get("worker-src")).toBe("'self'");
      expect(p.get("connect-src")).toBe("'none'");
      expect(p.get("frame-ancestors")).toBe("'none'");
    }
  });

  it("lets only the worker fetch and compile the module, and import what it writes", () => {
    const p = csp("/repl/worker.js");
    expect(p.get("script-src")).toBe("'self' blob: 'wasm-unsafe-eval'");
    expect(p.get("connect-src")).toBe("'self'");
    expect(p.get("default-src")).toBe("'none'");
  });

  it("lets the tour frame its live view, and nobody else", () => {
    for (const path of ["/tour/", "/tour/ui/", "/tour/main.js"]) {
      const p = csp(path);
      expect(p.get("frame-src")).toBe("'self'");
      expect(p.get("frame-ancestors")).toBe("'none'");
      expect(p.get("script-src")).toBe("'self'");
      expect(p.get("connect-src")).toBe("'none'");
    }
    const live = csp("/tour/live/");
    expect(live.get("frame-ancestors")).toBe("'self'");
    expect(headersFor(rules, "/tour/live/")["x-frame-options"]).toBe("SAMEORIGIN");
    expect(live.has("frame-src")).toBe(false);
    expect(live.get("script-src")).toBe("'self'");
    expect(live.get("connect-src")).toBe("'none'");
    expect([...csp("/tour/live/worker.js")]).toEqual([...csp("/repl/worker.js")]);
  });

  it("never allows 'unsafe-eval' or inline code", () => {
    const text = readFileSync(new URL("../repl/_headers", import.meta.url), "utf8");
    const policies = text.split("\n").filter((l) => /^\s*Content-Security-Policy:/.test(l));
    expect(policies.length).toBeGreaterThan(0);
    for (const policy of policies) {
      expect(policy).not.toMatch(/'unsafe-eval'|'unsafe-inline'/);
    }
  });

  it("keeps the other security headers on the worker and the module", () => {
    for (const path of ["/repl/worker.js", "/repl/telos-compiler.0123456789abcdef.wasm"]) {
      const h = headersFor(rules, path);
      expect(h["x-content-type-options"]).toBe("nosniff");
      expect(h["cross-origin-resource-policy"]).toBe("same-origin");
    }
    expect(
      headersFor(rules, "/repl/telos-compiler.0123456789abcdef.wasm")["cache-control"],
    ).toMatch(/immutable/);
  });

  it("lets other sites show the link-preview image, and only that", () => {
    const h = headersFor(rules, `/${SOCIAL_IMAGE.file}`);
    expect(h["cross-origin-resource-policy"]).toBe("cross-origin");
    expect(h["x-content-type-options"]).toBe("nosniff");
    expect(headersFor(rules, "/")["cross-origin-resource-policy"]).toBe("same-origin");
  });
});
