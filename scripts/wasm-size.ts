// The size of the Wasm modules (scripts/build-wasm.sh): the full module
// (target/wasm/telos.wasm), the runtime-only one (target/wasm/telos-runtime.wasm) and the one
// that compiles to JavaScript (target/wasm/telos-compiler.wasm), raw, gzip -9 and brotli -11, as a host would serve them. Builds them first; the
// runtime-only module must stay under the budget compressed (docs/artifacts.md).
//   mise run wasm:size        (or: node scripts/wasm-size.ts [--no-build])

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The runtime-only module's budget, brotli and gzip, in bytes. */
export const RUNTIME_BUDGET = 500 * 1024;

export interface Size {
  readonly file: string;
  readonly raw: number;
  readonly gzip: number;
  readonly brotli: number;
  readonly sha256: string;
}

export function measure(file: string): Size {
  const bytes = readFileSync(join(ROOT, file));
  return {
    file,
    raw: bytes.length,
    gzip: gzipSync(bytes, { level: 9 }).length,
    brotli: brotliCompressSync(bytes, {
      params: {
        [constants.BROTLI_PARAM_QUALITY]: 11,
        [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length,
      },
    }).length,
    sha256: createHash("sha256").update(bytes).digest("hex"),
  };
}

const kb = (n: number): string => `${(n / 1024).toFixed(1)} KiB`;

if (import.meta.main ?? process.argv[1] === fileURLToPath(import.meta.url)) {
  if (!process.argv.includes("--no-build")) {
    for (const flavor of ["full", "runtime", "compiler"]) {
      execFileSync(join(ROOT, "scripts", "build-wasm.sh"), [flavor], {
        cwd: ROOT,
        stdio: ["ignore", "inherit", "inherit"],
      });
    }
  }
  const full = measure("target/wasm/telos.wasm");
  const runtime = measure("target/wasm/telos-runtime.wasm");
  const compiler = measure("target/wasm/telos-compiler.wasm");
  const rev = execFileSync("git", ["rev-parse", "--short", "HEAD"], { cwd: ROOT })
    .toString()
    .trim();
  const dirty = execFileSync("git", ["status", "--porcelain"], { cwd: ROOT }).length > 0;
  console.log(`revision ${rev}${dirty ? " (uncommitted changes)" : ""}`);
  console.log("module                          raw          gzip -9      brotli -11");
  for (const s of [full, runtime, compiler]) {
    console.log(
      `${s.file.padEnd(32)}${kb(s.raw).padEnd(13)}${kb(s.gzip).padEnd(13)}${kb(s.brotli)}`,
    );
  }
  const pct = (a: number, b: number): string => `${Math.round((100 * a) / b)}%`;
  console.log(
    `runtime-only / full: raw ${pct(runtime.raw, full.raw)}, gzip ${pct(runtime.gzip, full.gzip)}, brotli ${pct(runtime.brotli, full.brotli)}`,
  );
  for (const s of [full, runtime, compiler]) console.log(`${s.file}  sha256 ${s.sha256}`);
  const over = Math.max(runtime.gzip, runtime.brotli) > RUNTIME_BUDGET;
  if (over) {
    console.error(`the runtime-only module is over its ${kb(RUNTIME_BUDGET)} compressed budget`);
    process.exit(1);
  }
}
