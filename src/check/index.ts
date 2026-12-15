// Effect API of the TypeScript reference checker ("telos-js/reference/check").
// Checking parses and analyses a script; it never runs script code or host
// handlers, and it is opt-in: the reference `load` and runtime behave exactly as
// without it. Hosts use "telos-js/check" (the Rust checker, src/wasm/check.ts).
//
//   import * as Check from "telos-js/reference/check";
//
//   const report = yield* Check.check(source);        // never fails on type errors
//   const program = yield* Check.loadChecked(source); // fails with TelosTypeError

import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import type * as Ast from "../ast.ts";
import { attemptLoad, type TelosRuntimeError, type TelosSyntaxError } from "../failures.ts";
import { parse } from "../parser.ts";
import { Program } from "../program.ts";
import { checkProgram } from "./checker.ts";
import { CheckReport, Diagnostic } from "./diagnostics.ts";

export {
  CheckReport,
  CheckStatus,
  Diagnostic,
  DiagnosticCode,
  Location,
  Severity,
  formatDiagnostic,
  statusOf,
} from "./diagnostics.ts";
export { checkProgram };

/** The checker rejected the script, or (unless allowed) could not verify all of it. */
export class TelosTypeError extends Schema.TaggedError<
  TelosTypeError,
  { readonly brand: unique symbol }
>()("TelosTypeError", {
  message: Schema.String,
  status: Schema.Literals(["incomplete", "rejected"]),
  diagnostics: Schema.Array(Diagnostic),
}) {}

export interface CheckOptions {
  /** Accept `incomplete` reports (parts the checker could not establish). Default false. */
  readonly allowIncomplete?: boolean;
}

const parseSource = (source: string): Effect.Effect<Ast.Program, TelosSyntaxError> =>
  Effect.catchTag(
    attemptLoad(() => parse(source)),
    "TelosRuntimeError",
    (e) => Effect.die(e),
  );

/** Check a script without running it. Type errors are in the report, not the error channel. */
export const check = Effect.fn("Telos.check")(function* (source: string) {
  const program = yield* parseSource(source);
  return checkProgram(program);
});

/** Fail with `TelosTypeError` unless the report is acceptable. */
export const requireVerified = (
  report: CheckReport,
  options: CheckOptions = {},
): Effect.Effect<CheckReport, TelosTypeError> => {
  if (report.status === "verified") return Effect.succeed(report);
  if (report.status === "incomplete" && options.allowIncomplete) return Effect.succeed(report);
  const status = report.status;
  const shown = report.diagnostics.filter((d) =>
    status === "rejected" ? d.severity === "error" : d.severity === "incomplete",
  );
  const first = shown[0];
  const message =
    status === "rejected"
      ? `Type check failed with ${shown.length} error(s)${first ? `; first: ${first.message}` : ""}`
      : `Type check incomplete: ${shown.length} part(s) not checked${first ? `; first: ${first.message}` : ""}`;
  return Effect.fail(new TelosTypeError({ message, status, diagnostics: report.diagnostics }));
};

/** Check, then build the program as `load` does. The runtime is unchanged. */
export const loadChecked = Effect.fn("Telos.loadChecked")(function* (
  source: string,
  options: CheckOptions = {},
): Effect.fn.Return<Program, TelosSyntaxError | TelosRuntimeError | TelosTypeError> {
  const ast = yield* parseSource(source);
  yield* requireVerified(checkProgram(ast), options);
  return yield* attemptLoad(() => new Program(ast));
});
