// The server's side of islands ("telos-js/ui"): answers the `Page` effect of lib/ui/telos/ui.telos, which draws a
// page as HTML.
//
//   import { pages } from "telos-js/ui";
//   import { manifest } from "./islands.telos.js"; // buildIslands (telos-js/ui/build) wrote it
//
//   export default worker(app, () => pages(manifest));
//
// Text and attributes are escaped, and the rules of ./nodes.ts hold for the page as they do in the browser.
import { printJson } from "../../../src/remote.ts";
import { sourceName, Tuple, Variant, type Value } from "../../../src/values.ts";
import { RecordValue, type HostFunctions } from "../../../src/wasm/runtime.ts";
import {
  attrsOf,
  audit,
  toPlain,
  UnsafeTree,
  VOID,
  type HostIsland,
  type HostNode,
} from "./nodes.ts";

/** Where the browser finds the code of the islands. Every address has a hash of its file in it. */
export interface Manifest {
  /** What wakes the islands of a page. Only a page with islands has it. */
  readonly start: string;
  readonly islands: Readonly<Record<string, IslandFiles>>;
}

export interface IslandFiles {
  readonly src: string;
  /** What `src` imports, so that the browser can load it at the same time. */
  readonly needs: ReadonlyArray<string>;
}

const ESCAPES: Readonly<Record<string, string>> = {
  "&": "&amp;",
  "<": "&lt;",
  ">": "&gt;",
  '"': "&quot;",
};
const escape = (text: string): string =>
  text.replace(/[&<>"]/g, (character) => ESCAPES[character] ?? character);

const attribute = (name: string, value: string): string => ` ${name}="${escape(value)}"`;

type PageNode = HostNode | HostIsland;

const link = (rel: string, href: string): string =>
  `<link${attribute("rel", rel)}${attribute("href", href)}>`;

/** `nodes` as HTML, which the browser's renderer can go on from. Throws `UnsafeTree` as that does. */
export const printNodes = (nodes: ReadonlyArray<HostNode>): string => {
  audit(nodes);
  return nodes.map((node) => printNode(node, noIslands)).join("");
};

const noIslands = (): string => {
  throw new UnsafeTree("only a page can have islands");
};

const printNode = (node: PageNode, island: (at: HostIsland["value"]) => string): string => {
  if (node._tag === "HostText") return escape(node.value);
  if (node._tag === "HostIsland") return island(node.value);
  const { tag, props, children } = node.value;
  let out = `<${tag}`;
  let held: string | undefined;
  for (const a of attrsOf(node.value)) out += attribute(a.name, a.value);
  for (const p of props) {
    if (p._tag === "Value" && HOLDS.has(tag)) held = p.value;
    else if (p._tag === "Value") out += attribute("value", p.value);
    else if (p.value) out += p._tag === "Checked" ? " checked" : " disabled";
  }
  out += ">";
  if (VOID.has(tag)) return out;
  if (tag === "textarea") return `${out}\n${escape(held ?? "")}</textarea>`;
  // The parser drops a line break right after <pre>, and the one after <textarea> above.
  const start = tag === "pre" ? "\n" : "";
  const inside = tag === "select" ? choose(children, held) : children;
  return `${out}${start}${inside.map((child) => printNode(child, island)).join("")}</${tag}>`;
};

/** Elements that show their `value` with what's in them, and not as an attribute. */
const HOLDS = new Set(["textarea", "select"]);

/** The options of a select that holds `value`, with the first one that has it marked. */
const choose = (options: ReadonlyArray<HostNode>, value: string | undefined): Array<HostNode> => {
  const at = options.findIndex(
    (o) =>
      o._tag === "HostEl" && o.value.attrs.some((a) => a.name === "value" && a.value === value),
  );
  return options.map((o, i) =>
    i === at && o._tag === "HostEl"
      ? { ...o, value: { ...o.value, attrs: [...o.value.attrs, { name: "selected", value: "" }] } }
      : o,
  );
};

/** `value`, a Json of std/json, with text for the numbers that `JSON.parse` would change. ./decoders.ts reads them. */
const readable = (value: Value): Value => {
  if (Array.isArray(value)) return value.map(readable);
  if (value instanceof Tuple) return new Tuple(value.items.map(readable));
  if (!(value instanceof Variant)) return value;
  const [item] = value.fields;
  const changed =
    (value.tag === "Integer" && !Number.isSafeInteger(Number(item))) ||
    (value.tag === "Real" && !Number.isFinite(item));
  if (changed) return new Variant(value.family, "Text", [String(item)]);
  return new Variant(value.family, value.tag, value.fields.map(readable));
};

/** What an island is started with, as JSON for the page. */
export const printProps = (props: Value): string => printJson(readable(props));

const islandOf = (v: object): unknown => {
  if (!(v instanceof Variant) || sourceName(v.tag) !== "HostIsland") return undefined;
  const [at] = v.fields;
  if (!(at instanceof RecordValue)) return undefined;
  const { name, props, load, drawn } = at.fields;
  return {
    _tag: "HostIsland",
    value: { name, props: printProps(props), load: toPlain(load), drawn: toPlain(drawn) },
  };
};

interface Head {
  readonly title: string;
  readonly description: string;
  readonly language: string;
  readonly styles: ReadonlyArray<string>;
}

const isHead = (v: unknown): v is Head =>
  typeof v === "object" && v !== null && "title" in v && "styles" in v && Array.isArray(v.styles);

// The checker has seen that `Html` gets a Head and a list of nodes, so this only tells TypeScript.
const isNodes = (v: unknown): v is ReadonlyArray<PageNode> => Array.isArray(v);

/** A page as HTML. An island is an element that has its first drawing in it, and says where its code is. */
export const printPage = (head: Value, body: Value, manifest: Manifest | undefined): string => {
  const [plain, nodes] = [toPlain(head), toPlain(body, islandOf)];
  if (!isHead(plain) || !isNodes(nodes)) throw new TypeError("Expected a Head and a list of nodes");
  audit(nodes, true);
  const early = new Set<string>();
  let islands = 0;
  const content = nodes.map((node) =>
    printNode(node, ({ name, props, load, drawn }) => {
      const files = manifest?.islands[name];
      if (files === undefined) {
        const known = Object.keys(manifest?.islands ?? {}).join(", ");
        throw new Error(`No island is called ${name}. The build found: ${known || "none"}`);
      }
      islands++;
      if (load._tag === "Now") for (const file of [files.src, ...files.needs]) early.add(file);
      const about =
        attribute("src", files.src) +
        (files.needs.length > 0 ? attribute("needs", files.needs.join(" ")) : "") +
        attribute("load", load._tag.toLowerCase()) +
        attribute("props", props);
      return `<telos-island${about}>${printNodes(drawn)}</telos-island>`;
    }),
  );
  const start = islands > 0 ? manifest?.start : undefined;
  return [
    "<!doctype html>\n",
    `<html${attribute("lang", plain.language)}>`,
    `<head><meta charset="utf-8">`,
    `<meta name="viewport" content="width=device-width, initial-scale=1">`,
    `<title>${escape(plain.title)}</title>`,
    plain.description === ""
      ? ""
      : `<meta name="description"${attribute("content", plain.description)}>`,
    ...plain.styles.map((href) => link("stylesheet", href)),
    ...Array.from(early, (href) => link("modulepreload", href)),
    start === undefined ? "" : `<script type="module"${attribute("src", start)}></script>`,
    "</head><body>",
    ...content,
    "</body></html>",
  ].join("");
};

/** Answers `Page`, for a program that imports the library as `ui`. A site without islands needs no manifest. */
export const pages = (manifest?: Manifest): HostFunctions => ({
  "Page@ui": { Html: (head: Value, body: Value) => printPage(head, body, manifest) },
});
