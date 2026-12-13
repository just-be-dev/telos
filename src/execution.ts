// One execution of a workflow entry, stepped by the host. Shared by the
// synchronous one-shot tokens of `Program#start` and the Effect driver.

import type * as Ast from "./ast.ts";
import { hostError, runtimeError } from "./errors.ts";
import {
  HOST,
  Tuple,
  UNIT,
  formatValue,
  fromHost,
  type Eval,
  type OpRequest,
  type Value,
} from "./values.ts";

export interface HostRequest {
  readonly effect: string;
  readonly op: string;
  readonly args: ReadonlyArray<Value>;
}
// --- executions ------------------------------------------------------------------

export type Step =
  | { readonly status: "done"; readonly value: Value }
  | { readonly status: "suspended"; readonly request: OpRequest };

/**
 * One execution of a workflow entry. Steps the outermost Telos generator and
 * stops at each operation that reaches the host. This is the shared engine
 * under the one-shot tokens of `start()` and the Effect driver.
 */
export class Execution {
  readonly #gen: Eval;
  readonly #available: ReadonlySet<string>;
  #suspended: OpRequest | null = null;

  constructor(gen: Eval, available: ReadonlySet<string>) {
    this.#gen = gen;
    this.#available = available;
  }

  /** The operation the execution waits on, if suspended. */
  get pending(): OpRequest | null {
    return this.#suspended;
  }

  /** First step. Throws a TelosError for runtime or capability failures. */
  begin(): Step {
    return this.#step(undefined);
  }

  /**
   * Answer the pending operation. The answer is checked against the declared
   * answer type first (spec §10, "Complete"); a rejected answer leaves the
   * execution suspended.
   */
  resume(answer: unknown): Step {
    const req = this.#suspended;
    if (req === null)
      throw runtimeError("Internal error: resumed an execution that is not suspended");
    const value = checkValue(
      req.opCase.answer,
      answer,
      `answer to ${req.effect}.${req.opCase.name}`,
    );
    this.#suspended = null;
    return this.#step(value);
  }

  /** Unwind a suspended execution (its installations' cleanup runs). No-op otherwise. */
  abort(): void {
    if (this.#suspended === null) return;
    this.#suspended = null;
    this.#gen.return(undefined);
  }

  #step(input: Value): Step {
    const r = this.#gen.next(input);
    if (r.done === true) return { status: "done", value: r.value };
    const { req, target } = r.value;
    if (target !== HOST) {
      this.#gen.return(undefined);
      throw runtimeError("Internal error: request escaped its installation");
    }
    if (!this.#available.has(req.effect)) {
      this.#gen.return(undefined);
      throw hostError(
        `Unhandled operation ${req.effect}.${req.opCase.name}: the host does not provide ${req.effect}`,
      );
    }
    this.#suspended = req;
    return { status: "suspended", request: req };
  }
}

export const hostRequest = (req: OpRequest): HostRequest =>
  Object.freeze({ effect: req.effect, op: req.opCase.name, args: req.args });

// --- host value checks ------------------------------------------------------------

// Shallow runtime check of host-supplied values against declared types.
// Only Int, Bool, String, Unit and tuples of them are checked; other types
// are accepted as-is because this prototype has no type checker.
export function checkValue(type: Ast.TypeNode | null, value: unknown, what: string): Value {
  if (type === null) return fromHost(value);
  if (type.kind === "TypeTuple") {
    if (!(value instanceof Tuple) || value.items.length !== type.items.length) {
      throw hostError(
        `Expected a ${type.items.length}-tuple for ${what}, got ${formatValue(fromHost(value))}`,
      );
    }
    type.items.forEach((t, i) => checkValue(t, value.items[i], what));
    return value;
  }
  if (type.kind !== "TypeName") return fromHost(value);
  const ok = (() => {
    switch (type.name) {
      case "Int":
        return typeof value === "bigint";
      case "Bool":
        return typeof value === "boolean";
      case "String":
        return typeof value === "string";
      case "Unit":
        return value === UNIT;
      default:
        return true;
    }
  })();
  if (!ok) throw hostError(`Expected ${type.name} for ${what}, got ${describeJs(value)}`);
  return fromHost(value);
}

function describeJs(v: unknown): string {
  if (v === undefined) return "undefined";
  if (typeof v === "number") return `the JS number ${v} (use a BigInt such as ${v}n for Int)`;
  try {
    return formatValue(fromHost(v));
  } catch {
    return typeof v;
  }
}
