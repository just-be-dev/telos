// Programs compiled to JavaScript ("telos-js/compiled"): what `telos compile --js` writes, as the
// same `Program` that `load` gives, so that a host doesn't have to know which it runs.
//
//   import * as module from "./app.js"; // telos compile --js app.telos
//   import { compiled } from "telos-js/compiled";
//
//   const program = compiled(module);
//   await program.run("main", [], { Ask: { Name: () => "Ada" } });
//
// It works with the Effect API too (`Telos.run(program, ...)`), and with `traceWith`. No
// WebAssembly is loaded. See docs/compiled-js.md.

import { UNIT, Tuple, Variant, type Value } from "./values.ts";
import {
  Opaque,
  Program,
  RangeValue,
  RecordValue,
  TelosWasmError,
  type ActorInfo,
  type Engine,
  type JsonFailure,
  type JsonValue,
  type Operation,
} from "./wasm/runtime.ts";

/** The default export of a compiled module. */
export interface CompiledProgram {
  readonly effects: ReadonlyArray<string>;
  readonly functions: ReadonlyArray<string>;
  /** What a host has to know to run the program's actors. */
  readonly actors: Readonly<Record<string, ActorInfo>>;
  /** SHA-256 of the artifact that `telos compile` writes for the program, in hex. */
  readonly artifact: string;
  /** Make values of the host's classes. */
  use(classes: object): unknown;
  /** The protocol's operations (docs/wasm-protocol.md), with host values in place of JSON. */
  request<A>(op: string, request: unknown): A;
}

/** A module that `telos compile --js` wrote. */
export interface CompiledModule {
  readonly default: CompiledProgram;
}

const hasFailure = (error: unknown): error is { readonly failure: JsonFailure } =>
  error instanceof Error && error.name === "TelosFailure" && "failure" in error;

class CompiledEngine implements Engine {
  readonly #program: CompiledProgram;
  readonly trapped = false;
  readonly #finalizer = new FinalizationRegistry<[Operation, string, number]>(([op, key, id]) => {
    this.#program.request(op, { [key]: id });
  });

  constructor(program: CompiledProgram) {
    this.#program = program;
  }

  request<A>(op: Operation, request: unknown): A {
    try {
      return this.#program.request<A>(op, request);
    } catch (error) {
      if (hasFailure(error)) throw new TelosWasmError(error.failure, this.decode);
      throw error;
    }
  }

  // The program takes and gives the host's own values.
  readonly encode = (value: unknown): unknown => value;
  readonly decode = (value: JsonValue): Value => value;

  track(owner: object, op: Operation, key: string, id: number): void {
    this.#finalizer.register(owner, [op, key, id], owner);
  }
  untrack(owner: object): void {
    this.#finalizer.unregister(owner);
  }
}

/**
 * The program in `module`. It has no checker or contract, so `contract` is refused, and
 * `step(budget)` needs a module compiled with `--metered`.
 */
export function compiled(module: CompiledModule): Program {
  const program = module.default;
  program.use({ UNIT, Tuple, Variant, RecordValue, RangeValue, Opaque });
  return new Program(new CompiledEngine(program), 1, {
    effects: program.effects,
    functions: program.functions,
    actors: program.actors,
    diagnostics: [],
  });
}
