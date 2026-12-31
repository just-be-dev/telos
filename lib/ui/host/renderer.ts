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
// tag and position, counted from both ends, so a line that comes or goes above a field
// leaves the field alone. The element with the focus is never moved, because that would
// take the focus away: its siblings move around it. Form state the user owns (`value`,
// `checked`) is written only when it differs, so typing is never interrupted.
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

/** The `keyCode` of a key that went to an input method. */
const COMPOSING = 229;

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
  /** What has the focus while a tree is drawn. */
  #focused: Element | null = null;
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
    this.#focused = this.#doc.activeElement;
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
    // Enter and Escape while text is composed, as for Japanese, are for the composition. Safari sends the Enter that
    // ends one after it, with the code that all of them had.
    if (event instanceof KeyboardEvent && (event.isComposing || event.keyCode === COMPOSING))
      return;
    const key = event instanceof KeyboardEvent ? event.key : "";
    if (!this.tell(type, event.target, key)) return;
    // The program owns submit and Escape; every other default stays (Tab still
    // moves focus, Enter still submits the form).
    if (type === "submit" || (type === "keydown" && key === "Escape")) event.preventDefault();
  }

  /** Report that `type` happened to `target`, whether or not it did just now. False if the view has no handler for it. */
  tell(type: string, target: EventTarget | null, key = ""): boolean {
    const owner = this.#ownerOf(target, type);
    if (target instanceof HTMLInputElement) this.#edited.delete(target);
    if (owner === undefined) return false;
    const value = owner instanceof HTMLInputElement ? owner.value : "";
    const checked = owner instanceof HTMLInputElement ? owner.checked : false;
    const listeners = (): Drawn["listeners"] | undefined => this.#drawn.get(owner)?.listeners;
    this.#report({
      value,
      key,
      checked,
      // Several things can happen before the program hears of the first, as when a password manager fills in a form. Each
      // render has new numbers, so it's the one of the last render that counts. No render after the first has a 0.
      get handler() {
        return listeners()?.get(type) ?? 0;
      },
    });
    return true;
  }

  /** The nearest drawn element, from the target up to the root, with a handler for `type`. */
  #ownerOf(target: EventTarget | null, type: string): Node | undefined {
    let at: Node | null = target instanceof Node ? target : null;
    while (at !== null && at !== this.#root) {
      if (this.#drawn.get(at)?.listeners.has(type) === true) return at;
      at = at.parentNode;
    }
    return undefined;
  }

  #patchChildren(parent: Node, nodes: ReadonlyArray<HostNode>): void {
    const existing = Array.from(parent.childNodes);
    const found = this.#adopting ? served(existing, nodes) : this.#match(existing, nodes);
    const wanted = nodes.map((node, i) => this.#patchChild(found[i], node));
    const used = new Set(wanted);
    for (const child of existing) if (!used.has(child)) parent.removeChild(child);
    // Move nodes into order, touching only those out of place.
    let at: Node | null = parent.firstChild;
    for (const dom of wanted) {
      // What is in the way of the focus goes to the end, and gets its place from there.
      if (dom !== at && this.#focused !== null && dom.contains(this.#focused)) {
        while (at !== null && at !== dom) {
          const next: Node | null = at.nextSibling;
          parent.appendChild(at);
          at = next;
        }
      }
      if (dom === at) at = at.nextSibling;
      else parent.insertBefore(dom, at);
    }
  }

  #patchChild(found: Node | undefined, node: HostNode): Node {
    if (node._tag === "HostText") {
      if (found === undefined) return this.#doc.createTextNode(node.value);
      if (found.textContent !== node.value) found.textContent = node.value;
      return found;
    }
    const el = found instanceof HTMLElement ? found : this.#create(node.value);
    this.#patchElement(el, node.value);
    return el;
  }

  /** Whether `node` can go on as the DOM node `at`. */
  #fits(at: Node | undefined, node: HostNode | undefined): boolean {
    if (at === undefined || node === undefined) return false;
    if (node._tag === "HostText") return at.nodeType === Node.TEXT_NODE;
    const drawn = this.#drawn.get(at);
    return drawn?.tag === node.value.tag && drawn.key === node.value.key;
  }

  /**
   * What each of `nodes` goes on as. First come those that fit at the start and at the end, so what's drawn in between,
   * or no longer is, doesn't shift the rest. In the middle a key finds its element anywhere, and the others take the first one left that fits.
   */
  #match(
    existing: ReadonlyArray<Node>,
    nodes: ReadonlyArray<HostNode>,
  ): ReadonlyArray<Node | undefined> {
    const found = Array.from<Node | undefined>({ length: nodes.length });
    let [from, end, last] = [0, existing.length, nodes.length];
    while (from < end && from < last && this.#fits(existing[from], nodes[from])) {
      found[from] = existing[from];
      from++;
    }
    while (from < end && from < last && this.#fits(existing[end - 1], nodes[last - 1]))
      found[--last] = existing[--end];
    const keyed = new Map<string, Node>();
    const others: Array<Node> = [];
    for (const child of existing.slice(from, end)) {
      const key = this.#drawn.get(child)?.key ?? "";
      if (key === "") others.push(child);
      else keyed.set(key, child);
    }
    for (let i = from; i < last; i++) {
      const node = nodes[i];
      const key = node?._tag === "HostEl" ? node.value.key : "";
      if (key === "") {
        const at = others.findIndex((child) => this.#fits(child, node));
        if (at >= 0) [found[i]] = others.splice(at, 1);
      } else if (this.#fits(keyed.get(key), node)) {
        found[i] = keyed.get(key);
        keyed.delete(key);
      }
    }
    return found;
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

/** What each of `nodes` goes on as in `existing`, HTML that the server printed from the same view. */
const served = (
  existing: Array<Node>,
  nodes: ReadonlyArray<HostNode>,
): ReadonlyArray<Node | undefined> => {
  let cursor = 0;
  const next = (fits: (n: Node) => boolean): Node | undefined => {
    const at = existing.findIndex((n, i) => i >= cursor && fits(n));
    if (at >= 0) cursor = at + 1;
    return existing[at];
  };
  return nodes.map((node) => {
    if (node._tag === "HostEl")
      return next((n) => n instanceof HTMLElement && n.localName === node.value.tag);
    // In HTML an empty text is nothing, and two in a row are one.
    if (node.value === "") return undefined;
    const text = next((n) => n.nodeType === Node.TEXT_NODE);
    if (text instanceof Text && text.data.startsWith(node.value) && text.length > node.value.length)
      existing.splice(cursor, 0, text.splitText(node.value.length));
    return text;
  });
};
