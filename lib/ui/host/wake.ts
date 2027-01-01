// Runs the program of an island on what the server drew (./islands.ts loads this with the first one).
import type { CompiledModule } from "../../../src/compiled.ts";
import { finished, Stops, toPlain, type DomEvent, type HostNode } from "./nodes.ts";
import { Renderer } from "./renderer.ts";

/** What an island's own module gives: it starts the program in `root`, and `missed` tells what happened there before. */
export type Wake = (root: HTMLElement, missed: () => ReadonlyArray<Missed>) => Promise<Awake>;

/** The type of an event, and what it happened to. */
export type Missed = readonly [string, EventTarget | null];

export interface Awake {
  /** Ends the program and what it has under way, and lets it clean up. */
  stop(): void;
}

/** What answers an effect: a function for each of its operations. */
type Answers = Readonly<Record<string, (...args: Array<unknown>) => unknown>>;

/** What this uses of a compiled module, which brings its own classes. */
export interface IslandProgram {
  readonly UNIT: unknown;
  readonly RecordValue: new (fields: Readonly<Record<string, unknown>>) => unknown;
  readonly default: CompiledModule["default"] & {
    run(
      entry: string,
      args: ReadonlyArray<unknown>,
      handlers: Readonly<Record<string, Answers>>,
    ): Promise<unknown>;
  };
}

// The checker has seen that `Render` gets a list of nodes, so this only tells TypeScript.
const isNodes = (v: unknown): v is ReadonlyArray<HostNode> => Array.isArray(v);
const isFocus = (v: unknown): v is { readonly value: string } =>
  typeof v === "object" && v !== null && "value" in v && typeof v.value === "string";

/**
 * Starts `entry` in `root`. `props` makes its argument of the JSON that the page has, and `others` answers what the
 * island needs besides `Dom`.
 */
export const wake = async (
  module: IslandProgram,
  entry: string,
  props: (json: unknown) => unknown,
  root: HTMLElement,
  missed: () => ReadonlyArray<Missed>,
  others: Readonly<Record<string, Answers>> = {},
): Promise<Awake> => {
  const { UNIT, RecordValue, default: program } = module;
  const events: Array<DomEvent> = [];
  /** Set while the program waits for an event. */
  let next: { give(event: DomEvent): void; end(error: Error): void } | undefined;
  let idle: () => void = () => {};
  const waiting = (): Promise<void> => new Promise((resolve) => (idle = resolve));
  const report = (event: DomEvent): void => {
    if (next === undefined) events.push(event);
    else next.give(event);
  };
  const renderer = new Renderer(root, report, { adopt: true });
  const stopped = new Error("The island was taken out of the page");
  let ended = false;
  const stops = new Stops();
  const value = (event: DomEvent): unknown => {
    stops.heard(event);
    return new RecordValue({ ...event, handler: BigInt(event.handler) });
  };
  const first = waiting();
  const run = program.run(entry, [props(JSON.parse(root.getAttribute("props") ?? "null"))], {
    ...others,
    "Dom@ui": {
      Render: (nodes) => {
        const plain = toPlain(nodes);
        if (isNodes(plain)) renderer.render(plain);
        return UNIT;
      },
      Next: () => {
        if (ended) throw stopped;
        const event = events.shift();
        if (event !== undefined) return value(event);
        return new Promise((resolve, reject) => {
          next = {
            give: (event) => {
              next = undefined;
              resolve(value(event));
            },
            end: reject,
          };
          idle();
        });
      },
      Perform: (command) => {
        const plain = toPlain(command);
        if (isFocus(plain)) renderer.focus(plain.value);
        return UNIT;
      },
      Finished: (work) => {
        report(finished(work));
        return UNIT;
      },
      Stopped: async (work) => {
        await stops.of(work).asked;
        return UNIT;
      },
      Stop: (work) => {
        stops.of(work).ask();
        return UNIT;
      },
    },
  });
  const failed = run.then(
    () => {},
    (error: unknown) => {
      if (error !== stopped) throw error;
    },
  );
  await Promise.race([first, failed]);
  // One after another, as they would have come: a handler is looked up in what is drawn by then. No event is made
  // again, because the browser has done its part (a box is ticked, a link followed).
  const again = async (happened: ReadonlyArray<Missed>): Promise<void> => {
    for (const [type, target] of happened) {
      const settled = waiting();
      if (renderer.tell(type, target)) await Promise.race([settled, failed]);
    }
  };
  await again(renderer.edited);
  await again(missed());
  failed.catch(reportError);
  return {
    stop: () => {
      ended = true;
      next?.end(stopped);
    },
  };
};
