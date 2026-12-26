// Why the journal refused something. The messages are the native journal's.

export type JournalErrorKind =
  /** The store failed, or another worker was first: then `cause` is a `StoreConflict`. */
  | "store"
  /** A record can't be read. */
  | "codec"
  /** The program refused the run: no such entry, wrong arguments, an effect without a binding. */
  | "start"
  /** The journal is of another program, build, format or bindings. */
  | "version"
  /** The program did something else than the journal says. Nothing was sent or added. */
  | "divergence"
  /** A value that no journal can hold, such as a function. */
  | "not-durable"
  /** An answer to something that isn't pending: late, twice, of another run or another input. */
  | "stale"
  /** An answer of the wrong type. The operation still waits. */
  | "refused"
  /** The journal is empty, or isn't. */
  | "journal"
  /**
   * The run needed more memory than the program's `limits.maxBytes`. The journal is as it was, so
   * the run can be recovered with a higher limit.
   */
  | "limit"
  /** An append failed before, so this worker can't go on: recover the run from the store. */
  | "poisoned";

export class JournalError extends Error {
  readonly kind: JournalErrorKind;
  constructor(kind: JournalErrorKind, message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = "JournalError";
    this.kind = kind;
  }
}
