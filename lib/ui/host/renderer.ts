// Draws the handler-free trees Telos sends with `Dom.Render` into one root
// element, and reports DOM events back by handler number.
//
// Safe by construction: text becomes Text nodes (never parsed as HTML), only the
// tags and attributes that ./nodes.ts lists are drawn, and nothing the program sends
// can add a script, an inline handler (`on*`) or a link that runs one. A tree that
// breaks a rule is refused whole, before the document changes.
//
// Reconciliation is plain and keyed: a child with a `key` keeps its DOM element
// (and so its focus and caret) wherever it moves; an unkeyed child is matched by
// position and tag. Form state the user owns (`value`, `checked`) is written only
// when it differs, so typing is never interrupted.
//
// Asked to `adopt`, the first render goes on from HTML that the server drew from the same view: elements that fit are
// kept as they are, with what the visitor has typed in them by then, and only what differs is changed.
import {
  attrsOf,
  audit,
  EVENTS,
  type DomEvent,
  type HostElement,
  type HostNode,
  type Prop,
} from "./nodes.ts";

export interface RendererOptions {
  /** Whether the root holds what the server drew. */
  readonly adopt?: boolean;
}

/** What the server prints as attributes and a view sets as properties. */
const PROPERTIES = new Set(["value", "checked", "disabled"]);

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
  #adopting: boolean;
  readonly #edited = new Map<HTMLInputElement, string>();

  constructor(
    root: HTMLElement,
    report: (event: DomEvent) => void,
    { adopt = false }: RendererOptions = {},
  ) {
    this.#adopting = adopt;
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
    this.#adopting = false;
  }

  /**
   * The fields that the visitor had changed before the first render, each with the event that says so. The program
   * hasn't heard of those yet: `tell` it. Until then they keep what they have.
   */
  get edited(): ReadonlyArray<readonly [string, HTMLInputElement]> {
    return Array.from(this.#edited, ([field, type]) => [type, field]);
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
    const key = event instanceof KeyboardEvent ? event.key : "";
    if (!this.tell(type, event.target, key)) return;
    // The program owns submit and Escape; every other default stays (Tab still
    // moves focus, Enter still submits the form).
    if (type === "submit" || (type === "keydown" && key === "Escape")) event.preventDefault();
  }

  /** Report that `type` happened to `target`, whether or not it did just now. False if the view has no handler for it. */
  tell(type: string, target: EventTarget | null, key = ""): boolean {
    const found = this.#handlerFor(target, type);
    if (target instanceof HTMLInputElement) this.#edited.delete(target);
    if (found === undefined) return false;
    const [owner, handler] = found;
    const value = owner instanceof HTMLInputElement ? owner.value : "";
    const checked = owner instanceof HTMLInputElement ? owner.checked : false;
    this.#report({ handler, value, key, checked });
    return true;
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
        // In HTML an empty text is nothing, and two in a row are one.
        const nothing = this.#adopting && node.value === "";
        const dom = nothing ? undefined : nextUnkeyed((n) => n.nodeType === Node.TEXT_NODE);
        if (this.#adopting && dom instanceof Text && dom.data.startsWith(node.value)) {
          if (dom.length > node.value.length)
            existing.splice(cursor, 0, dom.splitText(node.value.length));
        }
        if (dom === undefined) place(this.#doc.createTextNode(node.value));
        else {
          if (dom.textContent !== node.value) dom.textContent = node.value;
          place(dom);
        }
      } else {
        const e = node.value;
        const fits = (n: Node): n is HTMLElement =>
          n instanceof HTMLElement &&
          (this.#drawn.get(n)?.tag ?? (this.#adopting ? n.localName : "")) === e.tag;
        const found = e.key !== "" && !this.#adopting ? keyed.get(e.key) : nextUnkeyed(fits);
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
    if (this.#adopting && !this.#drawn.has(el))
      this.#drawn.set(el, {
        tag: e.tag,
        key: e.key,
        attrs: el.getAttributeNames().filter((name) => !PROPERTIES.has(name)),
        listeners: new Map(),
      });
    const drawn = this.#drawn.get(el);
    if (drawn === undefined) return;
    const names = new Set<string>();
    for (const a of attrsOf(e)) {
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
    if (this.#adopting && el instanceof HTMLInputElement) {
      if (p._tag === "Value" && el.value !== el.defaultValue) this.#edited.set(el, "input");
      if (p._tag === "Checked" && el.checked !== el.defaultChecked) this.#edited.set(el, "change");
    }
    if (p._tag !== "Disabled" && el instanceof HTMLInputElement && this.#edited.has(el)) return;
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
