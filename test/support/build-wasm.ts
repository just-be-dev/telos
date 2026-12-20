// Vitest global setup: build target/wasm/telos.wasm (Cargo is incremental, so an
// up-to-date module costs a second) before test/wasm.test.ts instantiates it.
// Set TELOS_WASM to a prebuilt module to skip the build and test that file instead.
import { update } from "../../scripts/wasm-artifact.ts";

export default function setup(): void {
  if (process.env["TELOS_WASM"] !== undefined) return;
  update();
}
