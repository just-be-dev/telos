// Embedding API for the Telos prototype interpreter.
//
// The spec leaves the host API open (§13, "Embedding"). This is one possible
// shape for a prototype, not a proposal for the final API:
//
//   const program = load(source);
//   program.call("main");                       // eager entry
//   let s = program.start("flow", [], { capabilities: ["Approval"] });
//   while (s.status === "suspended") s = s.resume(answerFor(s.request));
//   s.value;                                    // final answer
//
// or, with JS functions as host handlers:
//
//   await program.run("flow", [], { Approval: { Wait: async (text) => true } });
//
// `call` and `start` are synchronous and throw `TelosError`. `run` drives the
// execution with the Effect driver (src/driver.ts) and returns a Promise.

import type * as Ast from "./ast.ts";
import { hostError, runtimeError } from "./errors.ts";
import { runHostFunctions, type HostFunctions } from "./driver.ts";
import { Execution, hostRequest, checkValue, type HostRequest, type Step } from "./execution.ts";
import { apply, buildGlobals } from "./interpreter.ts";
import { parse } from "./parser.ts";
import { Closure, HOST_CTX, type Env, type OpRequest, type Value } from "./values.ts";

export type { HostFunctions, HostRequest };

// --- public shapes -------------------------------------------------------------

export interface Done {
  readonly status: "done";
  readonly value: Value;
}

export interface Cancelled {
  readonly status: "cancelled";
}

/** A one-shot token for a suspended execution: resume or cancel it once. */
export interface Suspended {
  readonly status: "suspended";
  readonly request: HostRequest;
  resume(answer: unknown): State;
  cancel(): Cancelled;
}

export type State = Done | Suspended;

export interface Signature {
  readonly name: string;
  readonly params: ReadonlyArray<string>;
  /** Compatibility flag: the entry needs at least one host capability. */
  readonly workflow: boolean;
  readonly requirements: ReadonlyArray<string>;
}

export interface StartOptions {
  readonly capabilities?: ReadonlyArray<string>;
}

// --- programs ------------------------------------------------------------------------

export function load(source: string): Program {
  return new Program(parse(source));
}

export class Program {
  readonly #env: Env;
  readonly #effects: ReadonlyMap<string, Ast.EffectDecl>;

  constructor(ast: Ast.Program) {
    const { env, effects } = buildGlobals(ast);
    this.#env = env;
    this.#effects = effects;
  }

  #entry(name: string): Closure {
    const cell = this.#env.vars.get(name);
    if (!cell || !(cell.value instanceof Closure)) throw hostError(`No function named ${name}`);
    return cell.value;
  }

  #checkArgs(fn: Closure, args: ReadonlyArray<unknown>): Array<Value> {
    if (args.length !== fn.params.length) {
      throw hostError(
        `${fn.name ?? "closure"} expects ${fn.params.length} argument(s), got ${args.length}`,
      );
    }
    return fn.params.map((p, i) =>
      checkValue(p.type, args[i], `argument ${p.name} of ${fn.name ?? "closure"}`),
    );
  }

  /** Describe the entry contract from the declared or inferred row. */
  signature(name: string): Signature {
    const fn = this.#entry(name);
    return {
      name,
      params: fn.params.map((p) => p.name),
      workflow: fn.requirements.length > 0,
      requirements: [...fn.requirements],
    };
  }

  /**
   * Call an entry with no outstanding requirements synchronously.
   */
  call(name: string, ...args: Array<unknown>): Value {
    const fn = this.#entry(name);
    if (fn.requirements.length) {
      throw hostError(`${name} requires host capabilities; use start() or run() to execute it`);
    }
    const values = this.#checkArgs(fn, args);
    const gen = apply(fn, values, HOST_CTX, null);
    const step = gen.next();
    // Defend against dependencies hidden by unsupported dynamic value flows.
    if (!step.done) {
      gen.return(undefined);
      throw runtimeError(
        `Unexpected host request for ${step.value.req.effect} in closed entry ${name}`,
      );
    }
    return step.value;
  }

  /**
   * Validate the entry and the host's capabilities, then create (but do not
   * step) an execution of `name(...args)`. Used by `start()` and
   * by the Effect driver.
   */
  open(name: string, args: ReadonlyArray<unknown>, capabilities: Iterable<string>): Execution {
    const fn = this.#entry(name);
    const values = this.#checkArgs(fn, args);
    const available = new Set(capabilities);
    for (const cap of available) {
      if (!this.#effects.has(cap)) {
        throw hostError(`Capability ${cap} is not an effect declared by the script`);
      }
    }
    // Validate requirements before executing script code (spec §10, "Start").
    const missing = fn.requirements.filter((r) => !available.has(r));
    if (missing.length > 0) {
      throw hostError(`${name} requires ${missing.join(", ")}, which the host does not provide`);
    }
    const gen = apply(fn, values, HOST_CTX, null);
    return new Execution(gen, available);
  }

  /**
   * Execute `name(...args)` until it finishes or
   * the host must answer an operation. Each suspension is a one-shot token.
   */
  start(name: string, args: ReadonlyArray<unknown> = [], options: StartOptions = {}): State {
    const execution = this.open(name, args, options.capabilities ?? []);
    return toState(execution, execution.begin());
  }

  /**
   * Convenience driver: answer each host request with a JS function
   * `handlers[Effect][Op](...args)` (sync or async).
   */
  async run(
    name: string,
    args: ReadonlyArray<unknown> = [],
    handlers: HostFunctions = {},
  ): Promise<Value> {
    return runHostFunctions(() => this.open(name, args, Object.keys(handlers)), handlers);
  }
}

function toState(execution: Execution, step: Step): State {
  if (step.status === "done") return Object.freeze({ status: "done", value: step.value });
  return suspension(execution, step.request);
}

function suspension(execution: Execution, req: OpRequest): Suspended {
  let consumed: "resumed" | "cancelled" | null = null;
  const take = (how: "resumed" | "cancelled"): void => {
    if (consumed !== null) {
      throw hostError(`This suspension token was already ${consumed}; a token is one-shot`);
    }
    consumed = how;
  };
  return Object.freeze({
    status: "suspended",
    request: hostRequest(req),
    resume(answer: unknown): State {
      take("resumed");
      return toState(execution, execution.resume(answer));
    },
    cancel(): Cancelled {
      take("cancelled");
      execution.abort();
      return Object.freeze({ status: "cancelled" });
    },
  });
}
