import { describe, expect, it } from "vitest";
import { verifiedArtifact, verify } from "../scripts/wasm-artifact.ts";

describe.skipIf(process.env["TELOS_WASM"] !== undefined)("Wasm release assets", () => {
  it("rejects mismatched assets and stale releases", () => {
    const { bytes, manifest } = verifiedArtifact();
    expect(() => verify(manifest, bytes.subarray(1))).toThrow(/sha256/);
    const sources = { ...manifest.sources, digest: "stale" };
    expect(() => verify({ ...manifest, sources }, bytes)).toThrow(/stale/);
  });
});
