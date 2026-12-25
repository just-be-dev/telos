// The UI library on a server ("telos-js/ui"): answers the `Page` effect of lib/ui/telos/ui.telos, which draws a page as
// HTML.
//
//   import { pages } from "telos-js/ui";
//
//   const html = await program.run("home", [], pages());
//
// Text and attributes are escaped, and the rules of ./nodes.ts hold for the page as they do in the browser.
import type { Value } from "../../../src/values.ts";
import type { HostFunctions } from "../../../src/wasm/runtime.ts";
import { attrsOf, audit, toPlain, VOID, type HostNode } from "./nodes.ts";

const ESCAPES: Readonly<Record<string, string>> = {
  "&": "&amp;",
  "<": "&lt;",
  ">": "&gt;",
  '"': "&quot;",
};
const escape = (text: string): string =>
  text.replace(/[&<>"]/g, (character) => ESCAPES[character] ?? character);

const attribute = (name: string, value: string): string => ` ${name}="${escape(value)}"`;

/** `nodes` as HTML. Throws `UnsafeTree` where the browser's renderer would. */
export const printNodes = (nodes: ReadonlyArray<HostNode>): string => {
  audit(nodes);
  return nodes.map(printNode).join("");
};

const printNode = (node: HostNode): string => {
  if (node._tag === "HostText") return escape(node.value);
  const { tag, props, children } = node.value;
  let out = `<${tag}`;
  for (const a of attrsOf(node.value)) out += attribute(a.name, a.value);
  for (const p of props) {
    if (p._tag === "Value") out += attribute("value", p.value);
    else if (p.value) out += p._tag === "Checked" ? " checked" : " disabled";
  }
  out += ">";
  if (VOID.has(tag)) return out;
  // The parser drops a line break right after <pre>.
  const start = tag === "pre" ? "\n" : "";
  return `${out}${start}${children.map(printNode).join("")}</${tag}>`;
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
const isNodes = (v: unknown): v is ReadonlyArray<HostNode> => Array.isArray(v);

/** A page as HTML. */
export const printPage = (head: Value, body: Value): string => {
  const [plain, nodes] = [toPlain(head), toPlain(body)];
  if (!isHead(plain) || !isNodes(nodes)) throw new TypeError("Expected a Head and a list of nodes");
  const { title, description, language, styles } = plain;
  return [
    "<!doctype html>\n",
    `<html${attribute("lang", language)}><head><meta charset="utf-8">`,
    `<meta name="viewport" content="width=device-width, initial-scale=1">`,
    `<title>${escape(title)}</title>`,
    description === "" ? "" : `<meta name="description"${attribute("content", description)}>`,
    ...styles.map((href) => `<link rel="stylesheet"${attribute("href", href)}>`),
    `</head><body>${printNodes(nodes)}</body></html>`,
  ].join("");
};

/** Answers `Page`, for a program that imports the library as `ui`. */
export const pages = (): HostFunctions => ({ "Page@ui": { Html: printPage } });
