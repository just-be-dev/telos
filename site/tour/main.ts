import { Effect, Layer } from "effect";
import { lessons, pathFor } from "./lessons.ts";
import { show } from "./Page.ts";

const root = document.getElementById("app");
const lesson = lessons.find((item) => pathFor(item) === location.pathname);
if (!root || !lesson) throw new Error("Missing tour root or lesson");
Effect.runFork(Layer.launch(show(lesson, root)));
