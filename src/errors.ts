// Errors raised by the interpreter. `kind` separates source problems found while
// loading ("syntax") from problems found while executing ("runtime") and
// contract violations at the host boundary ("host").
//
// The core (lexer, parser, evaluator) is synchronous and throws `TelosError`.
// The Effect API (src/effect.ts) turns each kind into its own typed failure.

export type TelosErrorKind = "syntax" | "runtime" | "host";

export interface Loc {
  readonly line: number;
  readonly col: number;
}

export class TelosError extends Error {
  readonly kind: TelosErrorKind;
  /** The message without the location suffix. */
  readonly reason: string;
  declare readonly loc?: Loc;

  constructor(kind: TelosErrorKind, message: string, loc?: Loc | null) {
    super(loc ? `${message} (line ${loc.line}, column ${loc.col})` : message);
    this.name = "TelosError";
    this.kind = kind;
    this.reason = message;
    // Only errors with a position carry `loc`, as before the port.
    if (loc) this.loc = { line: loc.line, col: loc.col };
  }
}

export const syntaxError = (message: string, loc?: Loc | null): TelosError =>
  new TelosError("syntax", message, loc);
export const runtimeError = (message: string, loc?: Loc | null): TelosError =>
  new TelosError("runtime", message, loc);
export const hostError = (message: string): TelosError => new TelosError("host", message);
