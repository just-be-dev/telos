import { writeFileSync } from "node:fs";
import { releaseName } from "../scripts/wasm-artifact.ts";
const r = await fetch(`https://github.com/just-be-dev/telos/releases/download/wasm-main/${releaseName("full")}`);
if (!r.ok) throw new Error(String(r.status));
writeFileSync("artifacts/telos.wasm", new Uint8Array(await r.arrayBuffer()));
