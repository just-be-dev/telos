// What wakes the islands of a page. Every page with islands has it, so it's small and imports nothing: the program and
// the renderer come with the first island that needs them.
//
// An island asleep is the HTML that the server drew. It wakes when its `load` says so, or as soon as somebody uses it:
// the click that woke it is given again once the program runs.
import type { Missed, Wake } from "./wake.ts";

const NEAR = "200px";

class TelosIsland extends HTMLElement {
  #awake: ReturnType<Wake> | undefined;
  readonly #missed: Array<Missed> = [];
  #watch: IntersectionObserver | undefined;

  connectedCallback(): void {
    if (this.#awake !== undefined) return;
    for (const type of ["pointerenter", "focusin"]) this.addEventListener(type, this.#wake);
    for (const type of ["click", "submit"]) this.addEventListener(type, this.#keep);
    const load = this.getAttribute("load");
    if (load === "now") this.#wake();
    else if (load === "seen") {
      this.#watch = new IntersectionObserver(
        (entries) => {
          if (entries.some((entry) => entry.isIntersecting)) this.#wake();
        },
        { rootMargin: NEAR },
      );
      this.#watch.observe(this);
    }
  }

  disconnectedCallback(): void {
    this.#watch?.disconnect();
    // An element that is only moved comes back in the same task.
    queueMicrotask(async () => {
      if (!this.isConnected) (await this.#awake)?.stop();
    });
  }

  /** What happened before the program could hear it. A form would leave the page. */
  readonly #keep = (event: Event): void => {
    if (event.type === "submit") event.preventDefault();
    this.#missed.push([event.type, event.target]);
    this.#wake();
  };

  readonly #wake = (): void => {
    if (this.#awake !== undefined) return;
    this.#watch?.disconnect();
    for (const href of (this.getAttribute("needs") ?? "").split(" "))
      if (href !== "") preload(href);
    const src = new URL(this.getAttribute("src") ?? "", document.baseURI).href;
    this.#awake = import(src).then((module: { readonly default: Wake }) =>
      module.default(this, () => {
        for (const type of ["click", "submit"]) this.removeEventListener(type, this.#keep);
        return this.#missed.splice(0);
      }),
    );
    // It stays as the server drew it, and links and the rest of the page work.
    this.#awake.catch((error: unknown) => {
      for (const type of ["click", "submit"]) this.removeEventListener(type, this.#keep);
      reportError(error);
    });
  };
}

const preload = (href: string): void => {
  const link = document.createElement("link");
  link.rel = "modulepreload";
  link.href = href;
  document.head.append(link);
};

customElements.define("telos-island", TelosIsland);
