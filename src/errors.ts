// The base error of the JS API. `kind` separates source problems found while
// loading ("syntax") from problems found while executing ("runtime") and
// contract violations at the host boundary ("host"). The Wasm adapter throws
// `TelosWasmError`, a subclass; the Effect API (src/wasm/effect.ts) turns each
// kind into its own typed failure (src/failures.ts).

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
