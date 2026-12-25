// Devtools for a host in development ("telos-js/devtools", docs/devtools.md): see every run
// of every Telos program in the process, and save one to go through it with `telos debug`.
// An app doesn't import this to be watched. Start it with one of these instead:
//
//   bun --preload telos-js/devtools/register app.ts     (or node --import)
//   import("telos-js/devtools/browser")                 in a page, in development

export {
  Recorder,
  type Delivery,
  type Recording,
  type TimelineRun,
  type TimelineSpan,
} from "./recorder.ts";
export { mount, type Source } from "./page.js";
