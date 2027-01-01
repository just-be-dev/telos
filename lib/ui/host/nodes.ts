// What a Telos view is on the host: nodes as plain data, and the rules for what may be drawn. The browser's
// renderer and the server's printer both go by them, so an island looks the same to either. Nothing here needs Effect,
// because it all goes to the browser with the first island.
import { sourceName } from "../../../src/values.ts";

export interface Attr {
  readonly name: string;
  readonly value: string;
}

export type Prop =
  | { readonly _tag: "Value"; readonly value: string }
  | { readonly _tag: "Checked"; readonly value: boolean }
  | { readonly _tag: "Disabled"; readonly value: boolean };

export interface Listener {
  readonly event: string;
  readonly handler: number;
}

export interface HostElement {
  readonly tag: string;
  readonly key: string;
  readonly attrs: ReadonlyArray<Attr>;
  readonly props: ReadonlyArray<Prop>;
  readonly listeners: ReadonlyArray<Listener>;
  readonly children: ReadonlyArray<HostNode>;
}

export type HostNode =
  | { readonly _tag: "HostText"; readonly value: string }
  | { readonly _tag: "HostEl"; readonly value: HostElement };

/** A component in a page that a server draws: `ui.island`. */
export interface HostIsland {
  readonly _tag: "HostIsland";
  readonly value: {
    readonly name: string;
    /** What it's started with, as JSON text. */
    readonly props: string;
    readonly load: { readonly _tag: string };
    readonly drawn: ReadonlyArray<HostNode>;
  };
}

/** A DOM event as the host reports it to `Dom.Next`. */
export interface DomEvent {
  readonly handler: number;
  readonly value: string;
  readonly key: string;
  readonly checked: boolean;
}

/** What `Dom.Next` gives once the work of this number is done (`Dom.Finished`). */
export const finished = (work: unknown): DomEvent => ({
  handler: -Number(work),
  value: "",
  key: "",
  checked: false,
});

/** Tells work that it should stop, by its number: `Dom.Stop` and `Dom.Stopped`, whichever is asked first. */
export class Stops {
  readonly #all = new Map<number, { readonly asked: Promise<void>; readonly ask: () => void }>();

  of(work: unknown): { readonly asked: Promise<void>; readonly ask: () => void } {
    const number = Number(work);
    const known = this.#all.get(number);
    if (known !== undefined) return known;
    let ask = (): void => {};
    const asked = new Promise<void>((resolve) => (ask = resolve));
    this.#all.set(number, { asked, ask });
    return { asked, ask };
  }

  /** The program gets `event` now. If it says that some work is done, nobody asks for that number again. */
  heard(event: DomEvent): void {
    this.#all.delete(-event.handler);
  }
}

/** A tree that breaks one of the rules below. It's refused whole. */
export class UnsafeTree extends Error {
  readonly _tag = "TelosUi.UnsafeTree";
}

/**
 * Telos values as plain data: a constructor becomes `{ _tag, value }` (one field)
 * or `{ _tag }` (none), a record an object, an Int a number. It goes by the shape of a value and not by
 * its class, since each compiled program brings its own classes. What `special` gives for a value is taken instead.
 */
export const toPlain = (v: unknown, special: (v: object) => unknown = () => undefined): unknown => {
  const plain = (field: unknown): unknown => toPlain(field, special);
  if (typeof v === "bigint") return Number(v);
  if (Array.isArray(v)) return v.map(plain);
  if (typeof v !== "object" || v === null || !("fields" in v)) return v;
  const taken = special(v);
  if (taken !== undefined) return taken;
  if ("tag" in v && Array.isArray(v.fields)) {
    const _tag = sourceName(String(v.tag));
    if (v.fields.length === 0) return { _tag };
    if (v.fields.length === 1) return { _tag, value: plain(v.fields[0]) };
    return { _tag, values: v.fields.map(plain) };
  }
  return Object.fromEntries(
    Object.entries(v.fields ?? {}).map(([name, field]) => [name, plain(field)]),
  );
};

const words = (list: string): ReadonlySet<string> => new Set(list.split(" "));

const TAGS = words(
  "div span p a img button input textarea select option fieldset legend label form dialog ul ol li header footer main section article aside nav h1 h2 h3 h4 " +
    "strong em small code pre blockquote time br hr",
);

/** Elements that have no end tag, and nothing in them. */
export const VOID = words("input img br hr");

/** Elements that can't have anything in them. A text area shows its `value`. */
const EMPTY = new Set([...VOID, "textarea"]);

const ATTRS = words(
  "id class type for role title placeholder autocomplete name tabindex href src alt width height loading lang datetime " +
    "value rows min max step minlength maxlength pattern required readonly inputmode closedby",
);

export const EVENTS = words("click input change submit keydown focusout close");

const INPUT_TYPES = words(
  "text search checkbox radio number range email password tel url date time submit button",
);

/** Attributes that hold an address, and the elements that may have them. */
const ADDRESSES: Readonly<Record<string, string>> = { href: "a", src: "img" };

/** Attributes that only one element may have. What a field holds is a property, and not its `value` here. */
const ONLY: Readonly<Record<string, string>> = { ...ADDRESSES, value: "option" };

/** Whether `address` is a path or for one of the usual schemes. Browsers drop spaces and control characters in one. */
const isSafe = (address: string): boolean => {
  // oxlint-disable-next-line no-control-regex
  const scheme = /^([^/?#:]*):/.exec(address.replace(/[\u0000-\u0020]/g, ""));
  return scheme === null || /^(?:https?|mailto|tel)$/i.test(scheme[1] ?? "");
};

/** The attributes of `e` to draw: a link that would run something loses its address, wherever it came from. */
export const attrsOf = (e: HostElement): ReadonlyArray<Attr> =>
  e.attrs.filter((a) => !(a.name in ADDRESSES) || isSafe(a.value));

/** Throws `UnsafeTree` if any element in `nodes` breaks the rules above. Only a page has islands. */
export const audit = (nodes: ReadonlyArray<HostNode | HostIsland>, page = false): void => {
  for (const node of nodes) {
    if (node._tag === "HostText") continue;
    if (node._tag === "HostIsland") {
      if (!page) throw new UnsafeTree("an island can't have another in it");
      audit(node.value.drawn);
      continue;
    }
    const e = node.value;
    if (!TAGS.has(e.tag)) throw new UnsafeTree(`tag <${e.tag}> is not drawn`);
    if (EMPTY.has(e.tag) && e.children.length > 0)
      throw new UnsafeTree(`<${e.tag}> can't have anything in it`);
    for (const a of e.attrs) {
      const ok =
        /^aria-[a-z]+$/.test(a.name) || (ATTRS.has(a.name) && (ONLY[a.name] ?? e.tag) === e.tag);
      if (!ok) throw new UnsafeTree(`attribute ${a.name} on <${e.tag}> is not drawn`);
      if (a.name === "type" && e.tag === "input" && !INPUT_TYPES.has(a.value))
        throw new UnsafeTree(`input type ${a.value} is not drawn`);
    }
    for (const l of e.listeners) {
      if (!EVENTS.has(l.event)) throw new UnsafeTree(`event ${l.event} is not handled`);
    }
    audit(e.children, page);
  }
};
