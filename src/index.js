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

import { parse } from "./parser.js";
import { TelosError, runtimeError, hostError } from "./errors.js";
import {
  HOST, HOST_CTX, buildGlobals, apply, execute, requirementNames,
} from "./interpreter.js";
import { UNIT, Tuple, Closure, formatValue } from "./values.js";

export { TelosError, UNIT, Tuple, formatValue };

export function load(source) {
  const ast = parse(source);
  const { env, effects } = buildGlobals(ast);
  return new Program(env, effects);
}

class Program {
  #env;
  #effects;
  constructor(env, effects) {
    this.#env = env;
    this.#effects = effects;
  }

  #entry(name) {
    const cell = this.#env.vars.get(name);
    if (!cell || !(cell.value instanceof Closure)) throw hostError(`No function named ${name}`);
    return cell.value;
  }

  #checkArgs(fn, args) {
    if (args.length !== fn.params.length) {
      throw hostError(`${fn.name} expects ${fn.params.length} argument(s), got ${args.length}`);
    }
    fn.params.forEach((p, i) => checkValue(p.type, args[i], `argument ${p.name} of ${fn.name}`));
  }

  // Describe the entry contract from the declared signature.
  signature(name) {
    const fn = this.#entry(name);
    return {
      name,
      params: fn.params.map((p) => p.name),
      workflow: fn.workflow,
      requirements: requirementNames(fn.ret),
    };
  }

  // Call an eager entry point and return its answer. Eager entries have a
  // closed requirement row, so they never suspend.
  call(name, ...args) {
    const fn = this.#entry(name);
    if (fn.workflow) {
      throw hostError(`${name} is a workflow constructor; use start() or run() to execute it`);
    }
    this.#checkArgs(fn, args);
    const gen = apply(fn, args, HOST_CTX, null);
    const step = gen.next();
    if (!step.done) throw runtimeError("Eager entry tried to suspend"); // unreachable: closed row
    return step.value;
  }

  // Construct the workflow `name(...args)` and execute it once. Returns a
  // state: { status: "done", value } or { status: "suspended", request,
  // resume(answer), cancel() }. Each suspension is a one-shot token.
  start(name, args = [], { capabilities = [] } = {}) {
    const fn = this.#entry(name);
    if (!fn.workflow) throw hostError(`${name} is eager; use call() instead`);
    this.#checkArgs(fn, args);
    const available = new Set(capabilities);
    for (const cap of available) {
      if (!this.#effects.has(cap)) throw hostError(`Capability ${cap} is not an effect declared by the script`);
    }
    // Validate requirements before executing script code (spec §10, "Start").
    const required = requirementNames(fn.ret);
    const missing = required.filter((r) => !available.has(r));
    if (missing.length > 0) {
      throw hostError(`${name} requires ${missing.join(", ")}, which the host does not provide`);
    }
    const effects = this.#effects;
    const gen = (function* () {
      const work = yield* apply(fn, args, HOST_CTX, null);
      return yield* execute(work, HOST_CTX, null);
    })();

    const step = (resumeWith) => {
      const r = gen.next(resumeWith);
      if (r.done) return Object.freeze({ status: "done", value: r.value });
      const { req, target } = r.value;
      if (target !== HOST) throw runtimeError("Internal error: request escaped its installation");
      if (!available.has(req.effect)) {
        gen.return(undefined);
        throw hostError(`Unhandled operation ${req.effect}.${req.opCase.name}: the host does not provide ${req.effect}`);
      }
      return suspension(req, effects, (answer) => step(answer), () => gen.return(undefined));
    };
    return step(undefined);
  }

  // Convenience driver: answer each host request with a JS function
  // `handlers[Effect][Op](...args)` (sync or async).
  async run(name, args = [], handlers = {}) {
    let state = this.start(name, args, { capabilities: Object.keys(handlers) });
    while (state.status === "suspended") {
      const { effect, op, args: opArgs } = state.request;
      const fn = handlers[effect]?.[op];
      if (typeof fn !== "function") {
        state.cancel();
        throw hostError(`Host provides ${effect} but has no function for ${effect}.${op}`);
      }
      state = state.resume(await fn(...opArgs));
    }
    return state.value;
  }
}

function suspension(req, effects, resumeStep, cancelStep) {
  let consumed = null;
  const take = (how) => {
    if (consumed) {
      throw hostError(`This suspension token was already ${consumed}; a token is one-shot`);
    }
    consumed = how;
  };
  return Object.freeze({
    status: "suspended",
    request: Object.freeze({ effect: req.effect, op: req.opCase.name, args: req.args }),
    resume(answer) {
      take("resumed");
      // Validate the completion against the declared answer (spec §10, "Complete").
      checkValue(req.opCase.answer, answer, `answer to ${req.effect}.${req.opCase.name}`);
      return resumeStep(answer);
    },
    cancel() {
      take("cancelled");
      cancelStep();
      return Object.freeze({ status: "cancelled" });
    },
  });
}

// Shallow runtime check of host-supplied values against declared types.
// Only Int, Bool, String, Unit and tuples of them are checked; other types
// are accepted as-is because this prototype has no type checker.
function checkValue(type, value, what) {
  if (!type) return;
  if (type.kind === "TypeTuple") {
    if (!(value instanceof Tuple) || value.items.length !== type.items.length) {
      throw hostError(`Expected a ${type.items.length}-tuple for ${what}, got ${formatValue(value)}`);
    }
    type.items.forEach((t, i) => checkValue(t, value.items[i], what));
    return;
  }
  if (type.kind !== "TypeName") return;
  const ok = {
    Int: () => typeof value === "bigint",
    Bool: () => typeof value === "boolean",
    String: () => typeof value === "string",
    Unit: () => value === UNIT,
  }[type.name];
  if (ok && !ok()) throw hostError(`Expected ${type.name} for ${what}, got ${describeJs(value)}`);
}

function describeJs(v) {
  if (v === undefined) return "undefined";
  if (typeof v === "number") return `the JS number ${v} (use a BigInt such as ${v}n for Int)`;
  try {
    return formatValue(v);
  } catch {
    return typeof v;
  }
}
