// What a Telos view is on the host: nodes as plain data, and the rules for what may be drawn. The browser's
// renderer and the server's printer both go by them. Nothing here needs Effect.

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

/** A DOM event as the host reports it to `Dom.Next`. */
export interface DomEvent {
  readonly handler: number;
  readonly value: string;
  readonly key: string;
  readonly checked: boolean;
}

/** A tree that breaks one of the rules below. It's refused whole. */
export class UnsafeTree extends Error {
  readonly _tag = "TelosUi.UnsafeTree";
}

/** The name a linked program gives a declaration (`HostEl@ui`) as its module wrote it. */
export const sourceName = (name: string): string => {
  const at = name.indexOf("@");
  return at < 0 ? name : name.slice(0, at);
};

/**
 * Telos values as plain data: a constructor becomes `{ _tag, value }` (one field)
 * or `{ _tag }` (none), a record an object, an Int a number. It goes by
 * the shape of a value and not by its class, since each compiled program brings its own classes.
 */
export const toPlain = (v: unknown): unknown => {
  if (typeof v === "bigint") return Number(v);
  if (Array.isArray(v)) return v.map(toPlain);
  if (typeof v !== "object" || v === null || !("fields" in v)) return v;
  if ("tag" in v && Array.isArray(v.fields)) {
    const _tag = sourceName(String(v.tag));
    if (v.fields.length === 0) return { _tag };
    if (v.fields.length === 1) return { _tag, value: toPlain(v.fields[0]) };
    return { _tag, values: v.fields.map(toPlain) };
  }
  return Object.fromEntries(
    Object.entries(v.fields ?? {}).map(([name, field]) => [name, toPlain(field)]),
  );
};

const words = (list: string): ReadonlySet<string> => new Set(list.split(" "));

const TAGS = words(
  "div span p a img button input label form ul ol li header footer main section article aside nav h1 h2 h3 h4 " +
    "strong em small code pre blockquote time br hr",
);

/** Elements that have no end tag, and nothing in them. */
export const VOID = words("input img br hr");

const ATTRS = words(
  "id class type for role title placeholder autocomplete name tabindex href src alt width height loading lang datetime",
);

export const EVENTS = words("click input change submit keydown focusout");

const INPUT_TYPES = words("text search checkbox submit button");

/** Attributes that hold an address, and the elements that may have them. */
const ADDRESSES: Readonly<Record<string, string>> = { href: "a", src: "img" };

/** Whether `address` is a path or for one of the usual schemes. Browsers drop spaces and control characters in one. */
const isSafe = (address: string): boolean => {
  // oxlint-disable-next-line no-control-regex
  const scheme = /^([^/?#:]*):/.exec(address.replace(/[\u0000-\u0020]/g, ""));
  return scheme === null || /^(?:https?|mailto|tel)$/i.test(scheme[1] ?? "");
};

/** The attributes of `e` to draw: a link that would run something loses its address, wherever it came from. */
export const attrsOf = (e: HostElement): ReadonlyArray<Attr> =>
  e.attrs.filter((a) => !(a.name in ADDRESSES) || isSafe(a.value));

/** Throws `UnsafeTree` if any element in `nodes` breaks the rules above. */
export const audit = (nodes: ReadonlyArray<HostNode>): void => {
  for (const node of nodes) {
    if (node._tag === "HostText") continue;
    const e = node.value;
    if (!TAGS.has(e.tag)) throw new UnsafeTree(`tag <${e.tag}> is not drawn`);
    if (VOID.has(e.tag) && e.children.length > 0)
      throw new UnsafeTree(`<${e.tag}> can't have anything in it`);
    for (const a of e.attrs) {
      const ok =
        /^aria-[a-z]+$/.test(a.name) ||
        (ATTRS.has(a.name) && (ADDRESSES[a.name] ?? e.tag) === e.tag);
      if (!ok) throw new UnsafeTree(`attribute ${a.name} on <${e.tag}> is not drawn`);
      if (a.name === "type" && e.tag === "input" && !INPUT_TYPES.has(a.value))
        throw new UnsafeTree(`input type ${a.value} is not drawn`);
    }
    for (const l of e.listeners) {
      if (!EVENTS.has(l.event)) throw new UnsafeTree(`event ${l.event} is not handled`);
    }
    audit(e.children);
  }
};
