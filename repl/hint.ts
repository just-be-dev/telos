// What the answer field says about a host request (no runtime dependencies: the
// REPL page and the tour import it). The engine fills `expects` from the program's
// host contract (answer.ts); a request without one has an answer of unknown type.

/** What the prompt tells the user about an expected answer. */
export interface AnswerHint {
  /** The type, as written: `String`, `List<Int>`. */
  readonly type: string;
  /** An answer of that type, as the user would type it. */
  readonly example: string;
  /** One sentence on how to write it. */
  readonly help: string;
}

/** The hint for an answer of unknown type. */
export const UNTYPED_HINT: AnswerHint = {
  type: "a value",
  example: 'Ada, 42, true, (1, "a"), Ok(1)',
  help: "Type a Telos value: plain text is a String, 42 an Int, 1.5 a Float, true a Bool.",
};

/** The answer field's placeholder and help line for a request. */
export const answerPrompt = (
  expects: AnswerHint | undefined,
): { readonly placeholder: string; readonly help: string } => {
  const hint = expects ?? UNTYPED_HINT;
  return {
    placeholder: `e.g. ${hint.example}`,
    help: expects ? `Expects ${expects.type}. ${hint.help}` : hint.help,
  };
};
