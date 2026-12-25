import type { Recording, TimelineRun, TimelineSpan } from "./recorder.ts";

/** Where the page gets its runs from: a `Recorder` in the same page, or a server's events. */
export interface Source {
  readonly runs: ReadonlyArray<TimelineRun>;
  subscribe(listener: (run: TimelineRun) => void): () => void;
  /** For the button that saves a run. */
  recording(id: number): Recording | undefined | Promise<Recording>;
}

/** Show `source` in `root`, and follow it. Returns how to take it away. */
export function mount(root: HTMLElement, source: Source): () => void;

/** The spans of a run in the order to show them, each under the one it happened in. */
export function outline(run: TimelineRun): Array<{ span: TimelineSpan; depth: number }>;

/** What a run that still goes waits for: the open operations with nothing open inside. */
export function waits(run: TimelineRun): Array<TimelineSpan>;
