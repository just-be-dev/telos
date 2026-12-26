import assert from "node:assert/strict";
import { TelosError } from "telos-js";

/**
 * `fn` throws a Telos error of `kind` whose message matches `pattern`. Kind "load"
 * is a program the checker rejects when it loads, before any code runs (the error's
 * kind is "syntax", its phase "check").
 */
export function throwsTelos(fn, kind, pattern) {
  assert.throws(fn, (e) => {
    assert.ok(e instanceof TelosError, `expected TelosError, got ${e}`);
    if (kind === "load") {
      assert.equal(e.kind, "syntax");
      assert.equal(e.phase, "check");
    } else {
      assert.equal(e.kind, kind);
    }
    assert.match(e.message, pattern);
    return true;
  });
}
