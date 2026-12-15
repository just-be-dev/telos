// The REPL entry: mounts the Effect UI page. See Page.ts.
import { BrowserHost } from "@effect/ui/html";
import { Effect, Layer } from "effect";
import { Repl } from "./Page.ts";

const root = document.getElementById("app");
if (root === null) throw new Error("index.html has no #app element");

Effect.runFork(Layer.launch(BrowserHost.mount(Repl, {}, root)));
