// What the tour's page and its live view tell each other, and what the live view and the worker that runs a program do.
//
//   page (../LiveView.ts)  <->  frame (./frame.ts)  <->  worker (./worker.ts)
//
// The frame is a document of its own, so what a program draws can't get at the page: not with a dialog in front of
// everything, a class the page has too, or a link. The program itself runs in the worker, which the frame can end at any time.
import type { DomEvent, HostNode } from "../../../lib/ui/host/nodes.ts";
import type { Outcome } from "../../../repl/engine.ts";

export type ToFrame =
  /** Show this program. `edited`: somebody is typing it, so wait for a pause. */
  | {
      readonly type: "run";
      readonly id: number;
      readonly source: string;
      readonly edited: boolean;
    }
  | { readonly type: "stop" };

export type FromFrame =
  /** The frame has loaded, and listens. */
  | { readonly type: "ready" }
  /** The program of the last `run` with this id has drawn. */
  | { readonly type: "drawn"; readonly id: number }
  /**
   * The program is over, or never began, with this outcome. `shown`: whether what's on the screen is another, which goes on.
   */
  | {
      readonly type: "ended";
      readonly id: number;
      readonly outcome: Outcome;
      readonly shown: boolean;
    }
  /** What's drawn needs this many pixels. */
  | { readonly type: "height"; readonly height: number };

export type ToWorker =
  | { readonly type: "start"; readonly source: string }
  /** The answer to `next`. */
  | { readonly type: "event"; readonly event: DomEvent }
  /** The answer to `render`. */
  | { readonly type: "drawn" }
  | { readonly type: "ping" };

export type FromWorker =
  /** The compiler is there. */
  | { readonly type: "loaded" }
  | { readonly type: "render"; readonly nodes: ReadonlyArray<HostNode> }
  | { readonly type: "next" }
  | { readonly type: "focus"; readonly id: string }
  /** Work beside the view is done: give `event` in its turn. */
  | { readonly type: "report"; readonly event: DomEvent }
  | { readonly type: "ended"; readonly outcome: Outcome }
  /** The answer to `ping`: the worker isn't stuck. */
  | { readonly type: "pong" };
