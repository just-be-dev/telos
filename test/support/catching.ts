import { assert } from "@effect/vitest";

/** What `f` throws. */
export function catching(f: () => unknown): unknown {
  try {
    f();
  } catch (error) {
    return error;
  }
  assert.fail("expected a throw");
}
