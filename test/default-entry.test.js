import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "telos-js";
import { load as loadByPath } from "../src/index.js";

test("src/index.js (by path) is the same default entry", () => {
  assert.equal(loadByPath, load);
});
