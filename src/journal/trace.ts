// Tracing a run that goes on from its journal (docs/tracing.md). The program runs again on the
// recorded answers, which an earlier worker has traced already. So those spans aren't started again,
// except the ones still open at the end of the journal: they are what this worker goes on with.

import type { TracedEnd, TracedSpan, Tracer } from "../wasm/trace.ts";

interface Held {
  readonly span: TracedSpan;
  readonly parent: Held | undefined;
  /** What the host's tracer made of it, once it was told. */
  told: { readonly span: unknown } | null;
}

export class ReplayTracer implements Tracer<Held> {
  readonly values: boolean;
  readonly skip: ReadonlyArray<string>;
  readonly within?: <A>(span: Held, handler: () => A) => A;
  readonly #tracer: Tracer;
  /** Open spans that the host's tracer doesn't know of, in the order they started. */
  readonly #held = new Set<Held>();
  #replaying: boolean;

  constructor(tracer: Tracer, replaying: boolean) {
    this.#tracer = tracer;
    this.#replaying = replaying;
    this.values = tracer.values ?? false;
    this.skip = tracer.skip ?? [];
    if (tracer.within !== undefined) {
      this.within = (span, handler) =>
        span.told === null || tracer.within === undefined
          ? handler()
          : tracer.within(span.told.span, handler);
    }
  }

  /** What comes now is new. */
  live(): void {
    if (!this.#replaying) return;
    this.#replaying = false;
    for (const held of this.#held) this.#tell(held, { ...held.span, replayed: true });
    this.#held.clear();
  }

  start(span: TracedSpan, parent: Held | undefined): Held {
    const held: Held = { span, parent, told: null };
    if (this.#replaying) this.#held.add(held);
    else this.#tell(held, span);
    return held;
  }

  end(held: Held, end: TracedEnd): void {
    if (held.told === null) this.#held.delete(held);
    else this.#tracer.end(held.told.span, end);
  }

  #tell(held: Held, span: TracedSpan): void {
    let { parent } = held;
    while (parent !== undefined && parent.told === null) ({ parent } = parent);
    held.told = { span: this.#tracer.start(Object.freeze(span), parent?.told?.span) };
  }
}
