// The devtools inside a page ("telos-js/devtools/browser"). Import it before the app loads
// its programs, in development only, so that a bundler leaves it out otherwise:
//
//   if (import.meta.env.DEV) await import("telos-js/devtools/browser");
//
// It adds a button in the corner that opens them.

import { mount } from "./page.js";
import { Recorder } from "./recorder.ts";

export const recorder = new Recorder().start();

const STYLE = `
:host { all: initial; }
.corner { position: fixed; right: 12px; bottom: 12px; z-index: 2147483647; font: 600 12px system-ui, sans-serif;
  padding: 6px 10px; border-radius: 6px; border: 1px solid #0003; background: #1c1b19; color: #fbfaf7; cursor: pointer; }
section { position: fixed; inset: auto 0 0 0; height: 60%; z-index: 2147483646; border-top: 1px solid #0004;
  box-shadow: 0 -6px 24px #0002; }
section[hidden] { display: none; }
`;

function add(): void {
  // In a shadow root neither the app's styles nor these reach the other.
  const place = document.createElement("telos-devtools");
  const root = place.attachShadow({ mode: "open" });
  const style = document.createElement("style");
  style.textContent = STYLE;
  const panel = document.createElement("section");
  panel.hidden = true;
  const button = document.createElement("button");
  button.type = "button";
  button.className = "corner";
  button.textContent = "Telos";
  button.setAttribute("aria-expanded", "false");
  let unmount: (() => void) | undefined;
  button.addEventListener("click", () => {
    panel.hidden = !panel.hidden;
    button.setAttribute("aria-expanded", String(!panel.hidden));
    unmount?.();
    unmount = panel.hidden ? undefined : mount(panel, recorder);
  });
  root.append(style, panel, button);
  document.body.append(place);
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", add, { once: true });
} else add();
