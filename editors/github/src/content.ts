// The content script: on every github.com page, colour the Telos it can find, then keep
// colouring as GitHub changes the page (Turbo and React navigation, diffs that load or
// expand, lines a long file renders as it scrolls, comments that appear).
//
// DOM changes are a Stream debounced into passes. A pass finds the units (github.ts),
// tokenizes them (plan.ts, cached by text) and paints ranges (highlight.ts), giving the
// page back every few milliseconds. Nothing leaves the page: no network, no storage, no
// messages, no logging beyond one console.debug line when a pass fails.

import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";
import * as Stream from "effect/Stream";
import grammarJson from "../../../syntaxes/telos.tmLanguage.json" with { type: "json" };
import { findUnits } from "./github.ts";
import { makePainter, type Painter } from "./highlight.ts";
import { planUnit, StreamCache } from "./plan.ts";
import { compile, type Grammar, type RawGrammar } from "./textmate.ts";

/** Time a pass may hold the main thread before it yields. */
const SLICE = Duration.millis(8);
/** Quiet time after the last DOM change before a pass runs. */
const DEBOUNCE = Duration.millis(120);

const raw: RawGrammar = grammarJson;

/** Mutations anywhere in the document, as a stream of ticks. */
const domChanges = (doc: Document): Stream.Stream<void> =>
  Stream.callback<void>(
    (queue) =>
      Effect.acquireRelease(
        Effect.sync(() => {
          const observer = new MutationObserver(() => Queue.offerUnsafe(queue, undefined));
          observer.observe(doc.documentElement, { childList: true, subtree: true, characterData: true });
          const onNavigate = () => Queue.offerUnsafe(queue, undefined);
          doc.addEventListener("turbo:load", onNavigate);
          doc.defaultView?.addEventListener("popstate", onNavigate);
          return { observer, onNavigate };
        }),
        ({ observer, onNavigate }) =>
          Effect.sync(() => {
            observer.disconnect();
            doc.removeEventListener("turbo:load", onNavigate);
            doc.defaultView?.removeEventListener("popstate", onNavigate);
          }),
      ),
    { bufferSize: 1, strategy: "dropping" },
  );

/** One pass over the page: every unit planned and painted, yielding between slices. */
const pass = Effect.fn("TelosGitHub.pass")(function* (
  doc: Document,
  grammar: Grammar,
  painter: Painter,
  cache: StreamCache,
) {
  const budget = Duration.toMillis(SLICE);
  let deadline = performance.now() + budget;
  const breathe = Effect.suspend(() =>
    performance.now() < deadline
      ? Effect.void
      : Effect.sleep(0).pipe(Effect.tap(() => Effect.sync(() => (deadline = performance.now() + budget)))),
  );
  const painted = new Set<Element>();
  for (const unit of findUnits(doc)) {
    const plan = planUnit(grammar, unit, cache);
    let step = plan.next();
    while (step.done !== true) {
      yield* breathe;
      step = plan.next();
    }
    for (const [el, spans] of step.value) {
      // The page may have moved on while this pass was waiting.
      if (!el.isConnected) continue;
      painter.paint(el, spans);
      painted.add(el);
    }
    yield* breathe;
  }
  painter.prune(painted);
});

const main = Effect.gen(function* () {
  const painter = makePainter(document);
  if (painter === undefined) return; // No CSS Custom Highlight API: leave the page as it is.
  const grammar = compile(raw);
  const cache = new StreamCache();
  const run = pass(document, grammar, painter, cache).pipe(
    Effect.catchCause((cause) => Effect.sync(() => console.debug("[telos-github] pass failed", cause))),
  );
  yield* run;
  yield* domChanges(document).pipe(
    Stream.debounce(DEBOUNCE),
    Stream.runForEach(() => run),
  );
});

Effect.runFork(Effect.scoped(main));
