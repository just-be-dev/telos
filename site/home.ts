// The homepage's only script. Where CSS scroll-driven animations work, site.css hands
// the lockup from the hero to the header by itself and this loads nothing more;
// elsewhere it loads the IntersectionObserver fallback (site/lockup.ts). Keep the
// condition identical to the @supports rule in site.css.
const SCROLL_TIMELINES = "(animation-timeline: view()) and (timeline-scope: --hero-lockup)";

const page = document.querySelector<HTMLElement>(".home");
if (page !== null && !CSS.supports(SCROLL_TIMELINES)) {
  void import("./lockup.ts").then(({ start }) => start(page));
}
