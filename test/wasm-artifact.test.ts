// The committed module (artifacts/telos.wasm) is what the site publishes, built by
// a runner without Cargo; these checks keep it honest where Cargo is available.
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { verifiedArtifact } from "../scripts/wasm-artifact.ts";
import { DEFAULT_WASM_PATH } from "../src/wasm/node.ts";

describe("artifacts/telos.wasm", () => {
  it("matches its manifest and the current Rust sources", () => {
    // Throws "stale ... run node scripts/wasm-artifact.ts update" after a change under crates/.
    expect(() => verifiedArtifact()).not.toThrow();
  });

  it.skipIf(process.env["TELOS_WASM"] !== undefined)(
    "has the same bytes as the module the test setup just built",
    () => {
      const { manifest } = verifiedArtifact();
      const fresh = createHash("sha256").update(readFileSync(DEFAULT_WASM_PATH)).digest("hex");
      expect(fresh, "rebuild with node scripts/wasm-artifact.ts update").toBe(manifest.sha256);
    },
  );
});
