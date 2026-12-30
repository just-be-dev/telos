// The libraries that the REPL and the tour can import besides std/, which the compiler has. The build puts their
// sources in the worker (build.ts), which hands them to the engine.
import { readFileSync } from "node:fs";
import type { Libraries } from "./engine.ts";

/** Each library's file, by the path that imports it. */
const FILES = [["actor", new URL("../lib/actor/actor.telos", import.meta.url)]] as const;

export const librarySources = (): Libraries =>
  new Map(FILES.map(([path, file]) => [path, readFileSync(file, "utf8")]));
