// Draws the handler-free trees Telos sends with `Dom.Render` into one root
// element, and reports DOM events back by handler number.
//
// Safe by construction: text becomes Text nodes (never parsed as HTML), only the
// tags and attributes below are drawn, and nothing the program sends can add a
// script, an inline handler (`on*`) or a URL attribute. A tree that breaks a rule
// is refused whole, before the document changes.
//
// Reconciliation is plain and keyed: a child with a `key` keeps its DOM element
// (and so its focus and caret) wherever it moves; an unkeyed child is matched by
// position and tag. Form state the user owns (`value`, `checked`) is written only
// when it differs, so typing is never interrupted.
import { Schema } from "effect";
import type { DomEvent, HostElement, HostNode, Prop } from "./protocol.ts";

export class UnsafeTree extends Schema.TaggedError<UnsafeTree, { readonly brand: unique symbol }>()(
  "TelosUi.UnsafeTree",
  {
    message: Schema.String,
  },
) {}

const TAGS = new Set([
  "div",
  "span",
  "p",
  "button",
  "input",
  "label",
  "form",
  "ul",
  "ol",
  "li",
  "header",
  "footer",
  "main",
  "section",
  "nav",
  "h1",
  "h2",
  "h3",
  "strong",
  "em",
  "small",
]);

const ATTRS = new Set([
  "id",
  "class",
  "type",
  "for",
  "role",
  "title",
  "placeholder",
  "autocomplete",
  "name",
  "tabindex",
]);

const EVENTS = new Set(["click", "input", "change", "submit", "keydown", "focusout"]);

const INPUT_TYPES = new Set(["text", "search", "checkbox", "submit", "button"]);

/** Throws `UnsafeTree` if any element in `nodes` breaks the rules above. */
export const audit = (nodes: ReadonlyArray<HostNode>): void => {
  for (const node of nodes) {
    if (node._tag === "HostText") continue;
    const e = node.value;
    if (!TAGS.has(e.tag)) throw new UnsafeTree({ message: `tag <${e.tag}> is not drawn` });
    for (const a of e.attrs) {
      const ok = ATTRS.has(a.name) || /^aria-[a-z]+$/.test(a.name);
      if (!ok) throw new UnsafeTree({ message: `attribute ${a.name} on <${e.tag}> is not drawn` });
      if (a.name === "type" && e.tag === "input" && !INPUT_TYPES.has(a.value))
        throw new UnsafeTree({ message: `input type ${a.value} is not drawn` });
    }
    for (const l of e.listeners) {
      if (!EVENTS.has(l.event))
        throw new UnsafeTree({ message: `event ${l.event} is not handled` });
    }
    audit(e.children);
  }
};

/** What the renderer remembers about an element it drew. */
interface Drawn {
  readonly tag: string;
  readonly key: string;
  attrs: ReadonlyArray<string>;
  listeners: Map<string, number>;
}

export class Renderer {
  readonly #root: HTMLElement;
  readonly #doc: Document;
  readonly #drawn = new WeakMap<Node, Drawn>();
  readonly #report: (event: DomEvent) => void;

  constructor(root: HTMLElement, report: (event: DomEvent) => void) {
    this.#root = root;
    this.#doc = root.ownerDocument;
    this.#report = report;
    // One delegated listener per event type, in the capture phase so non-bubbling
    // events still arrive.
    for (const type of EVENTS) {
      root.addEventListener(type, (event) => this.#deliver(type, event), { capture: true });
    }
  }

  render(nodes: ReadonlyArray<HostNode>): void {
    audit(nodes);
    this.#patchChildren(this.#root, nodes);
  }

  focus(id: string): void {
    const target = this.#root.ownerDocument.getElementById(id);
    if (target === null || !this.#root.contains(target)) return;
    target.focus();
    if (target instanceof HTMLInputElement && target.type === "text") {
      const end = target.value.length;
      target.setSelectionRange(end, end);
    }
  }

  #deliver(type: string, event: Event): void {
    const found = this.#handlerFor(event.target, type);
    if (found === undefined) return;
    const [owner, handler] = found;
    // The program owns submit and Escape; every other default stays (Tab still
    // moves focus, Enter still submits the form).
    if (type === "submit") event.preventDefault();
    const key = event instanceof KeyboardEvent ? event.key : "";
    if (type === "keydown" && key === "Escape") event.preventDefault();
    const value = owner instanceof HTMLInputElement ? owner.value : "";
    const checked = owner instanceof HTMLInputElement ? owner.checked : false;
    this.#report({ handler, value, key, checked });
  }

  /** The nearest drawn element, from the target up to the root, with a handler for `type`. */
  #handlerFor(target: EventTarget | null, type: string): [Node, number] | undefined {
    let at: Node | null = target instanceof Node ? target : null;
    while (at !== null && at !== this.#root) {
      const handler = this.#drawn.get(at)?.listeners.get(type);
      if (handler !== undefined) return [at, handler];
      at = at.parentNode;
    }
    return undefined;
  }

  #patchChildren(parent: Node, nodes: ReadonlyArray<HostNode>): void {
    const existing = Array.from(parent.childNodes);
    const keyed = new Map<string, Node>();
    for (const child of existing) {
      const d = this.#drawn.get(child);
      if (d !== undefined && d.key !== "") keyed.set(d.key, child);
    }
    const used = new Set<Node>();
    let cursor = 0;
    const nextUnkeyed = (fits: (n: Node) => boolean): Node | undefined => {
      while (cursor < existing.length) {
        const candidate = existing[cursor++];
        if (candidate === undefined || used.has(candidate)) continue;
        const d = this.#drawn.get(candidate);
        if (d !== undefined && d.key !== "") continue;
        if (fits(candidate)) return candidate;
      }
      return undefined;
    };
    const wanted: Array<Node> = [];
    const place = (dom: Node): void => {
      used.add(dom);
      wanted.push(dom);
    };
    for (const node of nodes) {
      if (node._tag === "HostText") {
        const dom = nextUnkeyed((n) => n.nodeType === Node.TEXT_NODE);
        if (dom === undefined) place(this.#doc.createTextNode(node.value));
        else {
          if (dom.textContent !== node.value) dom.textContent = node.value;
          place(dom);
        }
      } else {
        const e = node.value;
        const fits = (n: Node): n is HTMLElement =>
          n instanceof HTMLElement && this.#drawn.get(n)?.tag === e.tag;
        const found = e.key !== "" ? keyed.get(e.key) : nextUnkeyed(fits);
        const el = found !== undefined && fits(found) ? found : this.#create(e);
        this.#patchElement(el, e);
        place(el);
      }
    }
    for (const child of existing) if (!used.has(child)) parent.removeChild(child);
    // Move nodes into order, touching only those out of place (a focused input
    // that stays in place keeps its focus).
    let at: Node | null = parent.firstChild;
    for (const dom of wanted) {
      if (dom === at) at = at.nextSibling;
      else parent.insertBefore(dom, at);
    }
  }

  #create(e: HostElement): HTMLElement {
    const el = this.#doc.createElement(e.tag);
    this.#drawn.set(el, { tag: e.tag, key: e.key, attrs: [], listeners: new Map() });
    return el;
  }

  #patchElement(el: HTMLElement, e: HostElement): void {
    const drawn = this.#drawn.get(el);
    if (drawn === undefined) return;
    const names = new Set<string>();
    for (const a of e.attrs) {
      names.add(a.name);
      if (el.getAttribute(a.name) !== a.value) el.setAttribute(a.name, a.value);
    }
    for (const old of drawn.attrs) if (!names.has(old)) el.removeAttribute(old);
    drawn.attrs = Array.from(names);
    for (const p of e.props) this.#setProp(el, p);
    // `disabled` is the one property the program may also take away by leaving it out.
    if (!e.props.some((p) => p._tag === "Disabled") && "disabled" in el) el.disabled = false;
    drawn.listeners = new Map(e.listeners.map((l) => [l.event, l.handler]));
    this.#patchChildren(el, e.children);
  }

  #setProp(el: HTMLElement, p: Prop): void {
    switch (p._tag) {
      case "Value":
        if (el instanceof HTMLInputElement && el.value !== p.value) el.value = p.value;
        return;
      case "Checked":
        if (el instanceof HTMLInputElement && el.checked !== p.value) el.checked = p.value;
        return;
      case "Disabled":
        if (el instanceof HTMLButtonElement || el instanceof HTMLInputElement)
          el.disabled = p.value;
        return;
    }
  }
}
