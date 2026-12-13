// Errors raised by the prototype. `kind` separates source problems found while
// loading ("syntax") from problems found while executing ("runtime") and
// contract violations at the host boundary ("host").
export class TelosError extends Error {
  constructor(kind, message, loc) {
    super(loc ? `${message} (line ${loc.line}, column ${loc.col})` : message);
    this.name = "TelosError";
    this.kind = kind;
    if (loc) this.loc = loc;
  }
}

export const syntaxError = (message, loc) => new TelosError("syntax", message, loc);
export const runtimeError = (message, loc) => new TelosError("runtime", message, loc);
export const hostError = (message) => new TelosError("host", message);
