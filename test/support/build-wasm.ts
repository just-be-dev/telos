// Vitest global setup: build target/wasm/telos.wasm, the runtime-only
// target/wasm/telos-runtime.wasm and target/wasm/telos-compiler.wasm, which writes JavaScript (Blood is incremental, so up-to-date modules cost
// a second each) before the Wasm suites instantiate them.
// Set TELOS_WASM (and TELOS_RUNTIME_WASM and TELOS_COMPILER_WASM) to prebuilt modules to skip the builds
// and test those files instead.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { update } from "../../scripts/wasm-artifact.ts";

export default function setup(): void {
  if (process.env["TELOS_WASM"] === undefined) update("full");
  if (process.env["TELOS_COMPILER_WASM"] === undefined) update("compiler");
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
