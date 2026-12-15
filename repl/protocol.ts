// Messages between the page and the interpreter worker.
import type { Definition, Outcome } from "./engine.ts";

export type ToWorker =
  | { readonly type: "restore"; readonly defs: ReadonlyArray<Definition> }
  | { readonly type: "reset" }
  | { readonly type: "submit"; readonly id: number; readonly input: string }
  | { readonly type: "answer"; readonly id: number; readonly text: string }
  | { readonly type: "choose"; readonly id: number; readonly index: number }
  | { readonly type: "cancel"; readonly id: number };

export interface FromWorker {
  readonly id: number;
  readonly outcome: Outcome;
  /** True while a host request still waits for an answer (also after a bad answer). */
  readonly pending: boolean;
  /** The session's definitions after this step, for the sidebar and for restarts. */
  readonly defs: ReadonlyArray<Definition>;
}
