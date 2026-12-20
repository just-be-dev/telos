// The landing page's runnable example, loaded by site/home.ts. It replaces the
// static, highlighted copy that site/Landing.ts renders (the page without scripts)
// with the tour's editor and output, starting from the same source.
import { BrowserHost } from "@effect/ui/html";
import { Effect, Layer } from "effect";
import { LANDING_SOURCE } from "./source.ts";
import { workbench, workspace } from "./tour/Workbench.ts";

export const mount = (root: HTMLElement) => {
  root.replaceChildren();
  root.classList.add("live");
  Effect.runFork(
    Layer.launch(
      BrowserHost.mount(
        workbench({ name: "Example", source: LANDING_SOURCE, view: workspace }),
        {},
        root,
      ),
    ),
  );
};
