// What a Worker answers for the steps of a conversation ("telos-js/agent/conversation"). See conversation.telos.
//
//   export class Chat extends actor(app, "chat_object", () => conversationHost(generate), {
//     work: "chat_work",
//     bindings: CONVERSATION,
//   }) {}

import type { Bindings } from "../../src/journal/index.ts";
import type { HostFunctions } from "../../src/wasm/runtime.ts";
import type { Sent } from "../worker/jobs.ts";
import { MODEL, modelHost, type ModelReply, type ModelRequest } from "./host.ts";

const DRAFT = "Draft@conversation";

/** The bindings of `conversationHost`: a model is asked again if a crash lost its answer. */
export const CONVERSATION: Bindings = {
  [MODEL]: { version: "v1", class: "observation" },
  [DRAFT]: { version: "v1", class: "wait" },
};

/** An entry of a conversation's log in JSON: its name, and what it holds. */
export interface Entry {
  readonly Heard?: readonly [id: string, text: string];
  readonly Said?: { readonly text: string; readonly thinking: string };
  readonly Done?: readonly [id: string, answer: unknown];
  readonly Spent?: Readonly<
    Record<"input" | "output" | "cache_read" | "cache_write" | "dollars", number>
  >;
  readonly Stopped?: string;
  readonly Ended?: string;
  readonly [other: string]: unknown;
}

/** One request to the model. */
export interface Writing extends Sent {
  /** Shows a piece of the reply while it's written. If somebody stops the model, what it wrote by then is kept. */
  readonly write: (piece: string) => void;
}

/**
 * Answers `Model` with `generate`, and what it has written so far. `watch` hears each piece at once. None of that is stored:
 * after a crash the request has the same `id`, and what it writes starts over.
 */
export const conversationHost = (
  generate: (request: ModelRequest, sent: Writing) => Promise<ModelReply> | ModelReply,
  watch?: (piece: string, sent: Sent) => void,
): HostFunctions => {
  /** By the step's job. */
  const drafts = new Map<string, string>();
  return {
    ...modelHost((request, sent: Sent) => {
      drafts.set(sent.job, "");
      const write = (piece: string): void => {
        if (sent.signal.aborted) return;
        drafts.set(sent.job, (drafts.get(sent.job) ?? "") + piece);
        watch?.(piece, sent);
      };
      return generate(request, { ...sent, write });
    }),
    [DRAFT]: { Written: ({ job }: Sent) => drafts.get(job) ?? "" },
  };
};
