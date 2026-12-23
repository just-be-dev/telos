// Projects runs bun run build without Cargo. A local build can run offline.
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { ARTIFACT, MANIFEST, verifiedArtifact, verify, type Manifest } from "./wasm-artifact.ts";

const release = "https://github.com/just-be-dev/telos/releases/download/wasm-main";

async function download(name: string): Promise<Response> {
  const response = await fetch(`${release}/${name}`, {
    cache: "no-store",
    signal: AbortSignal.timeout(30_000),
  });
  if (!response.ok) throw new Error(`${name}: HTTP ${response.status}`);
  return response;
}

async function ensure(): Promise<void> {
  try {
    verifiedArtifact();
    return;
  } catch {
    console.log("Looking for a matching Wasm build on GitHub Releases");
  }

  // Deploys and CI start on the same push, and CI publishes about three minutes later.
  // Asset replacement is not atomic.
  const deadline = Date.now() + 10 * 60_000;
  for (;;) {
    try {
      const manifest: Manifest = await (await download("telos.wasm.json")).json();
      const bytes = new Uint8Array(await (await download("telos.wasm")).arrayBuffer());
      verify(manifest, bytes);
      mkdirSync(dirname(ARTIFACT), { recursive: true });
      writeFileSync(ARTIFACT, bytes);
      writeFileSync(MANIFEST, JSON.stringify(manifest));
      return;
    } catch (error) {
      if (Date.now() >= deadline) throw error;
      console.log(`Waiting for wasm-main: ${String(error)}`);
      await sleep(10_000);
    }
  }
}

await ensure();
