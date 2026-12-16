// Links a Telos program that imports `std/...` modules into one single-file program,
// for checking and running the standard library before the module loader (§11.5)
// lands in the core. It is a stand-in, not a loader: once `import` is implemented the
// same sources and tests run unchanged through the real thing and this file goes.
//
// What it does, line for line so diagnostics map back:
//
// - Resolves `import std/NAME ...` to `std/NAME.telos` (transitively, once each, no
//   cycles); any other import is an error.
// - Renames every top-level `fn` of module `std/NAME` to `std_NAME__fn`, in its own
//   module (bare references) and in importers (`NAME.fn` for a qualified import,
//   `fn` or its alias for a selective one). A private function named from another
//   module is an error, as it will be for the loader.
// - Drops `import` lines and the `pub` keyword. Errors, types and effects keep their
//   names, so they must be unique across the library.
//
// Limits (the loader has none of them): the rename is lexical, so a std module must
// not use one of its top-level function names for a local, parameter or field.
// Strings and comments are left alone.

import { existsSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

export class LinkError extends Error {
  override readonly name = "LinkError";
}

interface ImportDecl {
  readonly line: number;
  readonly specifier: string;
  readonly alias: string | undefined;
  readonly items: ReadonlyArray<{ readonly name: string; readonly local: string }> | undefined;
}

interface Parsed {
  readonly path: string;
  readonly text: string;
  readonly imports: ReadonlyArray<ImportDecl>;
  /** Top-level function names, with whether they are `pub`. */
  readonly fns: ReadonlyMap<string, boolean>;
}

const IMPORT =
  /^\s*(?:pub\s+)?import\s+([A-Za-z_][\w]*(?:\/[A-Za-z_][\w]*)*)(?:\s+as\s+([A-Za-z_]\w*))?(?:\.\{([^}]*)\})?\s*$/;
const FN = /^(pub\s+)?fn\s+([A-Za-z_]\w*)/;

function parse(path: string, text: string): Parsed {
  const imports: ImportDecl[] = [];
  const fns = new Map<string, boolean>();
  text.split("\n").forEach((line, i) => {
    if (/^\s*(?:pub\s+)?import\b/.test(line)) {
      const m = IMPORT.exec(line);
      if (!m) throw new LinkError(`${path}:${i + 1}: cannot read this import`);
      const items = m[3]?.split(",").flatMap((raw) => {
        const item = raw.trim();
        if (item === "") return [];
        const parts = /^([A-Za-z_]\w*)(?:\s+as\s+([A-Za-z_]\w*))?$/.exec(item);
        if (!parts) throw new LinkError(`${path}:${i + 1}: cannot read import item '${item}'`);
        return [{ name: parts[1] ?? "", local: parts[2] ?? parts[1] ?? "" }];
      });
      imports.push({ line: i, specifier: m[1] ?? "", alias: m[2], items });
      return;
    }
    const f = FN.exec(line);
    if (f?.[2] !== undefined) fns.set(f[2], f[1] !== undefined);
  });
  return { path, text, imports, fns };
}

const mangle = (specifier: string, name: string) => `${specifier.replace(/\//g, "_")}__${name}`;

/** Rewrites identifiers outside strings and comments. */
function rewrite(
  text: string,
  bare: ReadonlyMap<string, string>,
  qualified: ReadonlyMap<string, (member: string, at: string) => string | undefined>,
  where: string,
): string {
  let out = "";
  let i = 0;
  let line = 1;
  const n = text.length;
  while (i < n) {
    const c = text.charAt(i);
    if (c === "\n") line++;
    if (c === "/" && text[i + 1] === "/") {
      const end = text.indexOf("\n", i);
      const stop = end === -1 ? n : end;
      out += text.slice(i, stop);
      i = stop;
      continue;
    }
    if (c === '"') {
      let j = i + 1;
      while (j < n && text[j] !== '"') j += text[j] === "\\" ? 2 : 1;
      out += text.slice(i, j + 1);
      i = j + 1;
      continue;
    }
    if (/[A-Za-z_]/.test(c)) {
      let j = i;
      while (j < n && /\w/.test(text.charAt(j))) j++;
      const word = text.slice(i, j);
      const before = out.trimEnd().at(-1);
      const member = before === "." && !out.trimEnd().endsWith("..");
      const q = qualified.get(word);
      const dot = /^\.([A-Za-z_]\w*)/.exec(text.slice(j));
      if (!member && q && dot) {
        const target = q(dot[1] ?? "", `${where}:${line}`);
        if (target !== undefined) {
          out += target;
          i = j + dot[0].length;
          continue;
        }
      }
      const afterColon = /^\s*:(?!:)/.test(text.slice(j));
      const renamed = !member && !afterColon ? bare.get(word) : undefined;
      out += renamed ?? word;
      i = j;
      continue;
    }
    out += c;
    i++;
  }
  return out;
}

export interface Linked {
  /** The single-file program. */
  readonly text: string;
  /** Maps a 1-based line of `text` to `file:line`. */
  readonly origin: (line: number) => string;
}

/** Links `entryPath` (any Telos file) with the std modules it imports from `root/std`. */
export function link(root: string, entryPath: string): Linked {
  const modules = new Map<string, Parsed>();
  const order: string[] = [];
  const visiting: string[] = [];

  const load = (specifier: string, from: string): Parsed => {
    if (!specifier.startsWith("std/")) {
      throw new LinkError(
        `${from}: only std/ modules can be linked before the loader, not '${specifier}'`,
      );
    }
    const seen = modules.get(specifier);
    if (seen) return seen;
    if (visiting.includes(specifier)) {
      throw new LinkError(`import cycle: ${[...visiting, specifier].join(" -> ")}`);
    }
    const file = join(root, `${specifier}.telos`);
    if (!existsSync(file)) throw new LinkError(`${from}: no module ${specifier} (${file})`);
    visiting.push(specifier);
    const parsed = parse(relative(root, file), readFileSync(file, "utf8"));
    for (const imp of parsed.imports) load(imp.specifier, `${parsed.path}:${imp.line + 1}`);
    visiting.pop();
    modules.set(specifier, parsed);
    order.push(specifier);
    return parsed;
  };

  const resolveNames = (unit: Parsed, own: string | undefined) => {
    const bare = new Map<string, string>();
    const qualified = new Map<string, (member: string, at: string) => string | undefined>();
    if (own !== undefined) for (const name of unit.fns.keys()) bare.set(name, mangle(own, name));
    for (const imp of unit.imports) {
      const target = load(imp.specifier, `${unit.path}:${imp.line + 1}`);
      const exported = (name: string, at: string) => {
        const pub = target.fns.get(name);
        if (pub === undefined) return undefined; // a type, error or effect: unchanged
        if (!pub) throw new LinkError(`${at}: ${name} is private to ${imp.specifier}`);
        return mangle(imp.specifier, name);
      };
      if (imp.items) {
        for (const item of imp.items) {
          const t = exported(item.name, `${unit.path}:${imp.line + 1}`);
          if (t !== undefined) bare.set(item.local, t);
        }
      } else {
        const qualifier = imp.alias ?? imp.specifier.split("/").at(-1) ?? imp.specifier;
        qualified.set(qualifier, (member, at) => {
          const t = exported(member, at);
          if (t === undefined) {
            throw new LinkError(
              `${at}: ${imp.specifier} has no function ${member} (only functions are qualified here)`,
            );
          }
          return t;
        });
      }
    }
    return { bare, qualified };
  };

  const strip = (unit: Parsed) => {
    const lines = unit.text.split("\n");
    for (const imp of unit.imports) lines[imp.line] = "";
    return lines
      .map((l) => l.replace(/^pub\s+(?=(fn|error|type|effect|impl|opaque)\b)/, ""))
      .join("\n");
  };

  const entryText = readFileSync(entryPath, "utf8");
  const entry = parse(relative(root, entryPath), entryText);
  const entryNames = resolveNames(entry, undefined);

  const pieces: { path: string; text: string }[] = [];
  for (const specifier of order) {
    const unit = modules.get(specifier);
    if (unit === undefined) continue;
    const names = resolveNames(unit, specifier);
    pieces.push({
      path: unit.path,
      text: rewrite(strip(unit), names.bare, names.qualified, unit.path),
    });
  }
  pieces.push({
    path: entry.path,
    text: rewrite(strip(entry), entryNames.bare, entryNames.qualified, entry.path),
  });

  const starts: { start: number; path: string }[] = [];
  let text = "";
  let line = 1;
  for (const piece of pieces) {
    starts.push({ start: line, path: piece.path });
    const body = piece.text.endsWith("\n") ? piece.text : `${piece.text}\n`;
    text += body;
    line += body.split("\n").length - 1;
  }
  const origin = (l: number) => {
    const seg = [...starts].reverse().find((s) => s.start <= l);
    return seg ? `${seg.path}:${l - seg.start + 1}` : `?:${l}`;
  };
  return { text, origin };
}
