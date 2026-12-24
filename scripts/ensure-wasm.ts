// Projects runs bun run build without Blood. A local build can run offline.
// The site ships the module that compiles, so that is the one it gets.
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import {
  artifactPath,
  manifestPath,
  releaseName,
  verifiedArtifact,
  verify,
  type Manifest,
} from "./wasm-artifact.ts";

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
    verifiedArtifact("compiler");
    return;
  } catch {
    console.log("Looking for this commit's Wasm build on GitHub Releases");
  }

  // Deploys and CI start on the same push, and CI publishes about two minutes later.
  // The name holds the digest of this checkout's sources, so a commit that main has
  // moved past still finds its own module.
  const name = releaseName("compiler");
  const deadline = Date.now() + 10 * 60_000;
  for (;;) {
    try {
      const manifest: Manifest = await (await download(`${name}.json`)).json();
      const bytes = new Uint8Array(await (await download(name)).arrayBuffer());
      verify(manifest, bytes);
      mkdirSync(dirname(artifactPath("compiler")), { recursive: true });
      writeFileSync(artifactPath("compiler"), bytes);
      writeFileSync(manifestPath("compiler"), JSON.stringify(manifest));
      return;
    } catch (error) {
      if (Date.now() >= deadline) throw error;
      console.log(`Waiting for wasm-main: ${String(error)}`);
      await sleep(10_000);
    }
  }
}

await ensure();
