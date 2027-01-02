// The libraries that the REPL and the tour can import besides std/, which the compiler has. The build puts their
// sources in the worker (build.ts), which hands them to the engine.
import { readFileSync } from "node:fs";
import type { Libraries } from "./engine.ts";

const read = (file: string): string => readFileSync(new URL(file, import.meta.url), "utf8");

/** Each library's source, by the path that imports it. */
export const librarySources = (): Libraries =>
  new Map([["actor", read("../lib/actor/actor.telos")]]);

/** What the tour's UI lessons can import: the live view (site/tour/live/) can draw, and the REPL can't. */
export const uiLibrarySources = (): Libraries =>
  new Map([...librarySources(), ["ui", read("../lib/ui/telos/ui.telos")]]);
