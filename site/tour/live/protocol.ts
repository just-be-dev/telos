// What the tour's page and its live view tell each other, and what the live view and the worker that runs a program do.
//
//   page (../LiveWorkbench.ts)  <->  frame (./frame.ts)  <->  worker (./worker.ts)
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
  | { readonly type: "stop"; readonly id: number };

export type FromFrame =
  /** The frame has loaded, and listens. */
  | { readonly type: "ready" }
  /**
   * There's news of the program with this `id`, or the answer to `stop`: it has drawn for the first time, and then there's
   * no `outcome`, or it's over, maybe before it drew anything. `alive` and `drawn` are of what's on the screen, which can
   * be the program before it: whether it goes on, and whether there's anything.
   */
  | {
      readonly type: "news";
      readonly id: number;
      readonly outcome: Outcome | null;
      readonly alive: boolean;
      readonly drawn: boolean;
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
  /** The compiler is there, and looks at the program. */
  | { readonly type: "loaded" }
  /** The program passed, and runs. */
  | { readonly type: "started" }
  | { readonly type: "render"; readonly nodes: ReadonlyArray<HostNode> }
  | { readonly type: "next" }
  | { readonly type: "focus"; readonly id: string }
  /** Work beside the view is done: give `event` in its turn. */
  | { readonly type: "report"; readonly event: DomEvent }
  | { readonly type: "ended"; readonly outcome: Outcome }
  /** The answer to `ping`: the worker isn't stuck. */
  | { readonly type: "pong" };
