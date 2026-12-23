// Vitest global setup: build target/wasm/telos.wasm and the runtime-only
// target/wasm/telos-runtime.wasm (Blood is incremental, so up-to-date modules cost
// a second each) before the Wasm suites instantiate them.
// Set TELOS_WASM (and TELOS_RUNTIME_WASM) to prebuilt modules to skip the builds
// and test those files instead.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { update } from "../../scripts/wasm-artifact.ts";

export default function setup(): void {
  if (process.env["TELOS_WASM"] === undefined) update();
  if (process.env["TELOS_RUNTIME_WASM"] === undefined) {
    execFileSync(
      fileURLToPath(new URL("../../scripts/build-wasm.sh", import.meta.url)),
      ["runtime"],
      {
        stdio: ["ignore", "inherit", "inherit"],
      },
    );
  }
}
