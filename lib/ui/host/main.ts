// The browser entry of the task list demo: fetch and check the runtime, link the
// Telos modules the build embedded, and answer `Dom` with the Renderer. This file
// and ./renderer.ts are the only browser code; the app itself is lib/ui/telos/.
import { Effect, Layer, Queue, Schema } from "effect";
import * as Telos from "../../../src/wasm/effect.ts";
import { memoryModules } from "../../../src/wasm/index.ts";
import { ENTRY } from "./modules.ts";
import { mount } from "./mount.ts";
import type { DomEvent } from "./protocol.ts";
import { Renderer } from "./renderer.ts";

/** Set by lib/ui/build.ts. */
declare const TELOS_WASM_FILE: string;
declare const TELOS_WASM_SHA256: string;
declare const TELOS_UI_SOURCES: Record<string, string>;

class LoadFailed extends Schema.TaggedError<LoadFailed, { readonly brand: unique symbol }>()(
  "TelosUi.LoadFailed",
  {
    message: Schema.String,
  },
) {}

const hex = (buffer: ArrayBuffer): string =>
  Array.from(new Uint8Array(buffer), (b) => b.toString(16).padStart(2, "0")).join("");

const fetchModule = Effect.tryPromise({
  try: async () => {
    const url = new URL(TELOS_WASM_FILE, location.href);
    const response = await fetch(url);
    if (!response.ok) throw new Error(`HTTP ${response.status} for ${url.pathname}`);
    const bytes = await response.arrayBuffer();
    if (hex(await crypto.subtle.digest("SHA-256", bytes)) !== TELOS_WASM_SHA256)
      throw new Error(`${url.pathname} is not the module this page was built with`);
    return await WebAssembly.compile(bytes);
  },
  catch: (cause) => new LoadFailed({ message: String(cause) }),
});

const app = (root: HTMLElement) =>
  Effect.gen(function* () {
    const program = yield* Telos.loadModules(
      ENTRY,
      Telos.syncLoader(memoryModules(TELOS_UI_SOURCES)),
    );
    const events = yield* Queue.unbounded<DomEvent>();
    const renderer = new Renderer(root, (event) => Queue.offerUnsafe(events, event));
    root.removeAttribute("aria-busy");
    return yield* mount(program, "main", {
      render: (nodes) => Effect.sync(() => renderer.render(nodes)),
      next: Queue.take(events),
      report: (event) => Queue.offer(events, event),
      perform: (command) => Effect.sync(() => renderer.focus(command.value)),
    });
  }).pipe(Effect.scoped);

const showFailure = (root: HTMLElement, message: string) =>
  Effect.sync(() => {
    root.removeAttribute("aria-busy");
    const p = document.createElement("p");
    p.className = "failure";
    p.setAttribute("role", "alert");
    p.textContent = `The demo stopped: ${message}`;
    root.replaceChildren(p);
  });

const root = document.getElementById("app");
if (root !== null) {
  const program = Effect.gen(function* () {
    const module = yield* fetchModule;
    return yield* app(root).pipe(Effect.provide(Layer.fresh(Telos.layer(module))));
  }).pipe(
    Effect.tapCause((cause) => Effect.sync(() => console.error(cause))),
    Effect.catch((error) =>
      showFailure(root, "message" in error ? String(error.message) : String(error)),
    ),
  );
  Effect.runFork(program);
}
