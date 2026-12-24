import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { verifiedArtifact, verify } from "../scripts/wasm-artifact.ts";

/** Compared by digest: `toEqual` on a multi-megabyte `Uint8Array` walks it element by element and takes seconds. */
const sha256 = (bytes: Uint8Array): string => createHash("sha256").update(bytes).digest("hex");

describe.skipIf(process.env["TELOS_WASM"] !== undefined)("Wasm release assets", () => {
  it("match the local modules and source tree", () => {
    for (const [flavor, file] of [
      ["full", "telos.wasm"],
      ["compiler", "telos-compiler.wasm"],
    ] as const) {
      const local = readFileSync(new URL(`../target/wasm/${file}`, import.meta.url));
      const { bytes, manifest } = verifiedArtifact(flavor);
      expect(manifest.file).toBe(file);
      expect(local.length).toBe(bytes.length);
      expect(sha256(local)).toBe(sha256(bytes));
    }
  });

  it("rejects mismatched assets and stale releases", () => {
    const { bytes, manifest } = verifiedArtifact();
    expect(() => verify(manifest, bytes.subarray(1))).toThrow(/sha256/);
    const sources = { ...manifest.sources, digest: "stale" };
    expect(() => verify({ ...manifest, sources }, bytes)).toThrow(/stale/);
  });
});
