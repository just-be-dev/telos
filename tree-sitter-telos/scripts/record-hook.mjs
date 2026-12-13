// Loaded with `node --import` while running the interpreter's test suite.
// It swaps src/parser.ts for a wrapper that records every Telos source the
// tests parse, so the grammar can be checked against exactly those programs.
import { register } from "node:module";

register("./record-loader.mjs", import.meta.url);
