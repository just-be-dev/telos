import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { verifiedArtifact, verify } from "../scripts/wasm-artifact.ts";
import { DEFAULT_WASM_PATH } from "../src/wasm/node.ts";

/** Compared by digest: `toEqual` on a multi-megabyte `Uint8Array` walks it element by element and takes seconds. */
const sha256 = (bytes: Uint8Array): string => createHash("sha256").update(bytes).digest("hex");

describe.skipIf(process.env["TELOS_WASM"] !== undefined)("Wasm release assets", () => {
  it("matches the local module and source tree", () => {
    const local = readFileSync(DEFAULT_WASM_PATH);
    const { bytes } = verifiedArtifact();
    expect(local.length).toBe(bytes.length);
    expect(sha256(local)).toBe(sha256(bytes));
  });

  it("rejects mismatched assets and stale releases", () => {
    const { bytes, manifest } = verifiedArtifact();
    expect(() => verify(manifest, bytes.subarray(1))).toThrow(/sha256/);
    const sources = { ...manifest.sources, digest: "stale" };
    expect(() => verify({ ...manifest, sources }, bytes)).toThrow(/stale/);
  });
});
