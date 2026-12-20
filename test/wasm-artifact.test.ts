import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { verifiedArtifact, verify } from "../scripts/wasm-artifact.ts";
import { DEFAULT_WASM_PATH } from "../src/wasm/node.ts";

describe.skipIf(process.env["TELOS_WASM"] !== undefined)("Wasm release assets", () => {
  it("matches the local module and source tree", () => {
    expect(verifiedArtifact().bytes).toEqual(readFileSync(DEFAULT_WASM_PATH));
  });

  it("rejects mismatched assets and stale releases", () => {
    const { bytes, manifest } = verifiedArtifact();
    expect(() => verify(manifest, bytes.subarray(1))).toThrow(/sha256/);
    const sources = { ...manifest.sources, digest: "stale" };
    expect(() => verify({ ...manifest, sources }, bytes)).toThrow(/stale/);
  });
});
