// The homepage lockup handoff for browsers without CSS scroll-driven animations.
// site.css hides the header lockup there (when scripting is on) and shows it while
// the page carries `hero-out`, which this keeps in step with the hero heading.
import { Effect, Fiber, Queue, Stream } from "effect";

// Whether the hero heading has scrolled at least half under the sticky header. The
// observer's top edge is the header's bottom edge, so a header that wraps to two rows
// (narrow screens, larger text) re-creates the observer with the new height.
const heroOut = (heading: Element, header: Element) =>
  Stream.callback<boolean>((queue) =>
    Effect.acquireRelease(
      Effect.sync(() => {
        let intersections: IntersectionObserver | undefined;
        const observe = () => {
          intersections?.disconnect();
          const top = header.getBoundingClientRect().height;
          intersections = new IntersectionObserver(
            (entries) => {
              for (const entry of entries) {
                Queue.offerUnsafe(
                  queue,
                  entry.intersectionRatio < 0.5 && entry.boundingClientRect.top < top,
                );
              }
            },
            { rootMargin: `${-top}px 0px 0px 0px`, threshold: [0, 0.5, 1] },
          );
          intersections.observe(heading);
        };
        // A ResizeObserver reports once on observe, which starts the first observer.
        const resizes = new ResizeObserver(observe);
        resizes.observe(header);
        return () => {
          resizes.disconnect();
          intersections?.disconnect();
        };
      }),
      (stop) => Effect.sync(stop),
    ),
  );

export const watchLockup = Effect.fn("Home.watchLockup")(function* (page: HTMLElement) {
  const heading = page.querySelector(".hero h1");
  const header = page.querySelector(".top");
  if (heading === null || header === null) return;
  yield* heroOut(heading, header).pipe(
    Stream.changes,
    Stream.runForEach((out) => Effect.sync(() => page.classList.toggle("hero-out", out))),
  );
});

// Watch while the page is shown. Leaving it (navigation, or entering the
// back/forward cache) disconnects the observers; coming back from the cache starts a
// fresh watch, whose first report corrects the state for the restored scroll position.
export const start = (page: HTMLElement) => {
  let fiber: Fiber.Fiber<void> | undefined = Effect.runFork(watchLockup(page));
  addEventListener("pagehide", () => {
    if (fiber !== undefined) Effect.runFork(Fiber.interrupt(fiber));
    fiber = undefined;
  });
  addEventListener("pageshow", (event) => {
    if (event.persisted && fiber === undefined) fiber = Effect.runFork(watchLockup(page));
  });
};
