// Messages from the page to the interpreter worker. FromWorkerSchema (schema.ts) is the reply.
import type { Definition } from "./engine.ts";

export type ToWorker =
  | { readonly type: "restore"; readonly defs: ReadonlyArray<Definition> }
  | { readonly type: "submit"; readonly id: number; readonly input: string }
  | { readonly type: "answer"; readonly id: number; readonly text: string }
  | { readonly type: "choose"; readonly id: number; readonly index: number }
  | { readonly type: "cancel"; readonly id: number };
