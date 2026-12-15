// Diagnostics of the static checker. Each has a stable `code`, a severity and
// the source position of the construct it is about.

import * as Schema from "effect/Schema";

export const DiagnosticCode = Schema.Literals([
  // Declarations and names
  "duplicate-declaration",
  "unknown-name",
  "unknown-type",
  "unknown-effect",
  "unknown-operation",
  // Values and calls
  "type-mismatch",
  "arity",
  "not-callable",
  "not-comparable",
  "immutable-assign",
  "if-without-else",
  // Errors and results (§8)
  "error-type-position",
  "err-operand",
  "propagate-non-result",
  "undeclared-error",
  "no-error-layer",
  "missing-ok",
  "unused-result",
  // Patterns and coverage (§2.3)
  "pattern",
  "non-exhaustive",
  "unreachable",
  // Implementations and machines (§6)
  "handler",
  "machine",
  // Requirement rows (§5), via src/requirements.ts
  "requirements",
  // A construct whose static meaning this checker does not establish
  "unchecked",
]);
export type DiagnosticCode = typeof DiagnosticCode.Type;

/**
 * `error`: the program is rejected. `warning`: accepted, but suspicious
 * (the spec's proposed diagnostics). `incomplete`: the checker could not
 * establish this part statically; the program is not reported as verified.
 */
export const Severity = Schema.Literals(["error", "warning", "incomplete"]);
export type Severity = typeof Severity.Type;

export const Location = Schema.Struct({ line: Schema.Int, col: Schema.Int });
export type Location = typeof Location.Type;

export const Diagnostic = Schema.Struct({
  code: DiagnosticCode,
  severity: Severity,
  message: Schema.String,
  loc: Schema.NullOr(Location),
});
export interface Diagnostic extends Schema.Schema.Type<typeof Diagnostic> {}

/** `rejected` if any error; `incomplete` if no error but something unchecked; else `verified`. */
export const CheckStatus = Schema.Literals(["verified", "incomplete", "rejected"]);
export type CheckStatus = typeof CheckStatus.Type;

export const CheckReport = Schema.Struct({
  status: CheckStatus,
  diagnostics: Schema.Array(Diagnostic),
  /** Inferred or declared types of top-level functions and handlers, by name. */
  types: Schema.Record(Schema.String, Schema.String),
});
export interface CheckReport extends Schema.Schema.Type<typeof CheckReport> {}

export function statusOf(diagnostics: ReadonlyArray<Diagnostic>): CheckStatus {
  if (diagnostics.some((d) => d.severity === "error")) return "rejected";
  if (diagnostics.some((d) => d.severity === "incomplete")) return "incomplete";
  return "verified";
}

/** `file:line:col: severity[code]: message`, as compilers print them. */
export function formatDiagnostic(d: Diagnostic, file = "<source>"): string {
  const where = d.loc ? `${file}:${d.loc.line}:${d.loc.col}` : file;
  return `${where}: ${d.severity}[${d.code}]: ${d.message}`;
}
