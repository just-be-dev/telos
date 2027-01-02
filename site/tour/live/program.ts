// Runs a UI program of the tour away from the page: what it draws and waits for goes through `Port`. Nothing here needs a
// worker, so the tests run it in Node (./worker.ts is its worker).
import {
  finished,
  Stops,
  toPlain,
  type DomEvent,
  type HostNode,
} from "../../../lib/ui/host/nodes.ts";
import { waits } from "../../../lib/ui/host/waits.ts";
import { REPL_LIMITS, type Outcome, type ReplEngine } from "../../../repl/engine.ts";
import { sourceName } from "../../../src/values.ts";
import { formatValue, RecordValue, TelosError, UNIT } from "../../../src/wasm/index.ts";
import { handlerOf } from "../../../src/wasm/runtime.ts";

export interface Port {
  /** The program is checked and compiled, and runs from here on. */
  started(): void;
  /** Resolves once the nodes are on the screen. */
  render(nodes: ReadonlyArray<HostNode>): Promise<void>;
  next(): Promise<DomEvent>;
  focus(id: string): void;
  /** An event that no user made, for `next` to give in its turn. */
  report(event: DomEvent): void;
}

/** What one drawing may hold. A program could make a tree that the browser takes minutes to lay out. */
export const MOST_ELEMENTS = 5_000;
export const LONGEST_TEXT = 200_000;

const DOM = "Dom@ui";

const isNodes = (v: unknown): v is ReadonlyArray<HostNode> => Array.isArray(v);
const isFocus = (v: unknown): v is { readonly value: string } =>
  typeof v === "object" && v !== null && "value" in v && typeof v.value === "string";

/** Throws if `nodes` is more than the live view draws. */
const measure = (nodes: ReadonlyArray<HostNode>): void => {
  let [elements, text] = [0, 0];
  const add = (node: HostNode): void => {
    elements += 1;
    if (node._tag === "HostText") text += node.value.length;
    else {
      for (const { value } of node.value.attrs) text += value.length;
      for (const { value } of node.value.props) text += String(value).length;
      node.value.children.forEach(add);
    }
    if (elements > MOST_ELEMENTS || text > LONGEST_TEXT)
      throw new TelosError(
        "host",
        `The live view draws up to ${MOST_ELEMENTS} elements and ${LONGEST_TEXT} characters at a time`,
      );
  };
  nodes.forEach(add);
};

type Answer = (args: ReadonlyArray<unknown>, signal: AbortSignal) => unknown;

/** What the live view answers: an effect's operations by name. */
const answersOf = (port: Port): Readonly<Record<string, Readonly<Record<string, Answer>>>> => {
  const stops = new Stops();
  const { Wait } = waits({ UNIT });
  return {
    [DOM]: {
      Render: async ([tree]) => {
        const nodes = toPlain(tree);
        if (isNodes(nodes)) {
          measure(nodes);
          await port.render(nodes);
        }
        return UNIT;
      },
      Next: async () => {
        const event = await port.next();
        stops.heard(event);
        return new RecordValue({ ...event, handler: BigInt(event.handler) });
      },
      Perform: ([command]) => {
        const plain = toPlain(command);
        if (isFocus(plain)) port.focus(plain.value);
        return UNIT;
      },
      Finished: ([work]) => {
        port.report(finished(work));
        return UNIT;
      },
      Stopped: async ([work]) => {
        await stops.of(work).asked;
        return UNIT;
      },
      Stop: ([work]) => {
        stops.of(work).ask();
        return UNIT;
      },
    },
    Wait: {
      Sleep: ([seconds], signal) => Wait.Sleep(seconds, { signal }),
      Receive: ([source]) => Wait.Receive(source),
    },
  };
};

/**
 * Checks `source` and runs its `main` until that ends, which one that draws only does with an error. Anything that isn't
 * a program with a `main` is run as in the other lessons.
 */
export const runLive = async (engine: ReplEngine, source: string, port: Port): Promise<Outcome> => {
  const outcome = await engine.submit(source);
  if (outcome.type === "request") return refused([outcome.effect]);
  if (outcome.type !== "defined" || !outcome.names.includes("main")) return outcome;
  try {
    const program = await engine.program("main");
    if (program === undefined) return await engine.submit("main()");
    const answers = answersOf(port);
    const needs = program.signature("main").requirements;
    const others = needs.filter((effect) => !(effect in answers));
    if (others.length > 0) return refused(others);
    port.started();
    const execution = program.open("main", [], { capabilities: needs, limits: REPL_LIMITS });
    const value = await execution.serve(({ effect, op, args }, signal) => {
      const answer = handlerOf(answers[effect], op);
      if (answer === undefined) throw new TelosError("host", `Nothing answers ${effect}.${op}`);
      return answer(args, signal);
    });
    return { type: "value", text: formatValue(value).slice(0, LONGEST_TEXT) };
  } catch (error) {
    return engine.ended(error);
  }
};

const refused = (effects: ReadonlyArray<string>): Outcome => ({
  type: "error",
  error: {
    kind: "host",
    message: `Nothing answers ${effects.map(sourceName).join(" and ")} here. The live view draws (\`Dom\`) and waits (\`Wait\`), so an \`impl\` has to answer the rest.`,
  },
});
