// The homepage's only script. It turns the static example into a runnable one
// (site/example.ts, loaded on demand). Where CSS scroll-driven animations work,
// site.css hands the lockup from the hero to the header by itself; elsewhere this
// also loads the IntersectionObserver fallback (site/lockup.ts). Keep the condition
// identical to the @supports rule in site.css.
const SCROLL_TIMELINES = "(animation-timeline: view()) and (timeline-scope: --hero-lockup)";

const page = document.querySelector<HTMLElement>(".home");
if (page !== null && !CSS.supports(SCROLL_TIMELINES)) {
  void import("./lockup.ts").then(({ start }) => start(page));
}

const example = document.getElementById("playground");
if (example !== null) {
  void import("./example.ts").then(({ mount }) => mount(example));
}
