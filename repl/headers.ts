// repl/_headers as Cloudflare Workers static assets apply it, for the local server
// (repl/serve.ts) and the tests: every rule whose path matches applies, in file
// order; `! Name` removes what earlier rules set; a header set twice is joined with
// ", ". Paths are absolute with `*` as a splat (no placeholders: _headers uses none).

export interface HeaderRule {
  readonly path: string;
  readonly set: ReadonlyArray<readonly [string, string]>;
  readonly unset: ReadonlyArray<string>;
}

export function parseHeaders(text: string): Array<HeaderRule> {
  const rules: Array<{ path: string; set: Array<[string, string]>; unset: Array<string> }> = [];
  for (const raw of text.split("\n")) {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) continue;
    if (line.startsWith("/")) {
      rules.push({ path: line, set: [], unset: [] });
      continue;
    }
    const rule = rules.at(-1);
    if (rule === undefined) throw new Error(`_headers: header before any path: ${line}`);
    if (line.startsWith("! ")) {
      rule.unset.push(line.slice(2).trim().toLowerCase());
      continue;
    }
    const colon = line.indexOf(":");
    if (colon <= 0) throw new Error(`_headers: expected "Name: value": ${line}`);
    rule.set.push([line.slice(0, colon).trim().toLowerCase(), line.slice(colon + 1).trim()]);
  }
  return rules;
}

const escape = (s: string): string => s.replace(/[.+?^${}()|[\]\\]/g, "\\$&");

const matches = (pattern: string, pathname: string): boolean =>
  new RegExp(`^${pattern.split("*").map(escape).join(".*")}$`).test(pathname);

/** The headers `rules` give `pathname` (lower-case names). */
export function headersFor(
  rules: ReadonlyArray<HeaderRule>,
  pathname: string,
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const rule of rules) {
    if (!matches(rule.path, pathname)) continue;
    for (const name of rule.unset) delete out[name];
    for (const [name, value] of rule.set) {
      const before = out[name];
      out[name] = before === undefined ? value : `${before}, ${value}`;
    }
  }
  return out;
}
