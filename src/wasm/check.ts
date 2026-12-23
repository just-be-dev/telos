// Effect API of the static checker on the Rust runtime ("telos-js/check"):
// crates/telos-check through the Wasm module. Checking parses and analyses a
// script; it never runs script code or host handlers.
//
//   import * as Check from "telos-js/check";
//
//   const report = yield* Check.check(source);        // never fails on type errors
//   const program = yield* Check.loadChecked(source); // fails with TelosTypeError
//   // both need a TelosWasm service: provide Check.layerDefault (or layer(bytes))
//
// The Rust runtime checks every `load`: a rejected script never loads, and neither does one the
// checker could not establish (`incomplete`). Diagnostics have the Rust shape
// (`phase`, `severity`, `code`, `message`, `line`, `col`, `rendered`...).

import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import type * as Scope from "effect/Scope";
import { TelosError } from "../errors.ts";
import {
  attemptExec,
  type TelosHostError,
  type TelosRuntimeError,
  TelosSyntaxError,
} from "../failures.ts";
import { TelosWasm, load } from "./effect.ts";
import type { CheckReport, Diagnostic, Program } from "./runtime.ts";

export { TelosWasm, TelosWasmUnavailable, layer, layerDefault } from "./effect.ts";
export type { CheckReport, Diagnostic } from "./runtime.ts";

/** A report's status. */
export type CheckStatus = "verified" | "incomplete" | "rejected";

const place = {
  span: Schema.optionalKey(Schema.Struct({ start: Schema.Int, end: Schema.Int })),
  line: Schema.optionalKey(Schema.Int),
  col: Schema.optionalKey(Schema.Int),
  range: Schema.optionalKey(Schema.Struct({ from: Schema.Int, to: Schema.Int })),
};

const DiagnosticSchema = Schema.Struct({
  phase: Schema.String,
  severity: Schema.String,
  code: Schema.String,
  message: Schema.String,
  ...place,
  rendered: Schema.optionalKey(Schema.String),
  related: Schema.optionalKey(
    Schema.Array(
      Schema.Struct({
        ...place,
        message: Schema.String,
        text: Schema.optionalKey(Schema.String),
        origin: Schema.optionalKey(Schema.String),
      }),
    ),
  ),
  help: Schema.optionalKey(
    Schema.Struct({
      message: Schema.String,
      edit: Schema.optionalKey(
        Schema.Struct({ ...place, text: Schema.String, origin: Schema.optionalKey(Schema.String) }),
      ),
    }),
  ),
});

/** The checker rejected the script, or could not verify all of it. */
export class TelosTypeError extends Schema.TaggedError<
  TelosTypeError,
  { readonly brand: unique symbol }
>()("TelosTypeError", {
  message: Schema.String,
  status: Schema.Literals(["incomplete", "rejected"]),
  diagnostics: Schema.Array(DiagnosticSchema),
}) {}

export interface CheckOptions {
  /** Accept `incomplete` reports (parts the checker could not establish). Default false. */
  readonly allowIncomplete?: boolean;
  /** The file name diagnostics are rendered with. */
  readonly name?: string;
}

const isError = (d: Diagnostic): boolean => d.severity === "error";

/** `file:line:col: severity[code]: message`, as compilers print them. */
export function formatDiagnostic(d: Diagnostic, file = "<source>"): string {
  const where = d.line === undefined ? file : `${file}:${d.line}:${d.col ?? 1}`;
  return `${where}: ${d.severity}[${d.code}]: ${d.message}`;
}

/**
 * Check a script without running it. Type errors are in the report, not the error
 * channel; a script that does not parse fails with `TelosSyntaxError`.
 */
export const check = Effect.fn("Telos.check")(function* (
  source: string,
  options: { readonly name?: string } = {},
): Effect.fn.Return<CheckReport, TelosSyntaxError | TelosHostError, TelosWasm> {
  const telos = yield* TelosWasm;
  const report = yield* Effect.catchTag(
    attemptExec(() => telos.check(source, options)),
    "TelosRuntimeError",
    (e) => Effect.die(e),
  );
  const syntax = report.diagnostics.find((d) => d.phase === "syntax" && isError(d));
  if (syntax !== undefined) {
    const loc = syntax.line === undefined ? null : { line: syntax.line, col: syntax.col ?? 1 };
    const { message } = new TelosError("syntax", syntax.message, loc);
    return yield* new TelosSyntaxError({
      message,
      reason: syntax.message,
      ...(loc === null ? {} : { loc }),
    });
  }
  return report;
});

/** Fail with `TelosTypeError` unless the report is acceptable. */
export const requireVerified = (
  report: CheckReport,
  options: CheckOptions = {},
): Effect.Effect<CheckReport, TelosTypeError> => {
  if (report.status === "verified") return Effect.succeed(report);
  if (report.status === "incomplete" && options.allowIncomplete) return Effect.succeed(report);
  const status = report.status === "incomplete" ? "incomplete" : "rejected";
  const shown = report.diagnostics.filter((d) =>
    status === "rejected" ? isError(d) : !isError(d),
  );
  const first = shown[0];
  const message =
    status === "rejected"
      ? `Type check failed with ${shown.length} error(s)${first ? `; first: ${first.message}` : ""}`
      : `Type check incomplete: ${shown.length} part(s) not checked${first ? `; first: ${first.message}` : ""}`;
  return Effect.fail(new TelosTypeError({ message, status, diagnostics: report.diagnostics }));
};

/**
 * Check, then load the program (freed when the scope closes). Fails with
 * `TelosTypeError` unless the report is `verified`: the Rust runtime does not run
 * an `incomplete` program, so there is no `allowIncomplete` here.
 */
export const loadChecked = (
  source: string,
): Effect.Effect<
  Program,
  TelosSyntaxError | TelosRuntimeError | TelosHostError | TelosTypeError,
  TelosWasm | Scope.Scope
> =>
  Effect.gen(function* () {
    yield* requireVerified(yield* check(source));
    return yield* load(source);
  });
