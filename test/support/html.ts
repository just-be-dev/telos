// A stand-in for the `h` of @effect/ui that writes HTML text, for views that only build elements.
type Child = string | false | null | undefined | Made;

const escaped = (text: string): string =>
  text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");
const textOf = (child: Child): string =>
  typeof child === "string" ? escaped(child) : child ? child.html : "";

class Made {
  readonly #tag: string;
  readonly #attributes: string;
  readonly #inner: string;
  constructor(tag: string, attributes = "", inner = "") {
    this.#tag = tag;
    this.#attributes = attributes;
    this.#inner = inner;
  }
  get html(): string {
    return `<${this.#tag}${this.#attributes}>${this.#inner}</${this.#tag}>`;
  }
  class(...names: ReadonlyArray<string>): Made {
    return this.attr("class", names.join(" "));
  }
  attr(name: string, value: string): Made {
    return new Made(this.#tag, `${this.#attributes} ${name}="${escaped(value)}"`, this.#inner);
  }
  children(...children: ReadonlyArray<Child>): Made {
    return new Made(this.#tag, this.#attributes, this.#inner + children.map(textOf).join(""));
  }
}

/** `h.div`, `h.pre` and so on, for a view that takes the `h` of any page. */
export const h = new Proxy(Object.create(null), { get: (_, tag) => new Made(String(tag)) });

export const htmlOf = (made: unknown): string => {
  if (!(made instanceof Made)) throw new Error("not made with this h");
  return made.html;
};
