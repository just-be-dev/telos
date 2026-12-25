// Build the release assets locally or verify them without Blood on the Projects runner: `full`,
// telos.wasm, and `compiler`, telos-compiler.wasm, which the site ships.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export const ROOT = fileURLToPath(new URL("..", import.meta.url));

/** Which module: scripts/build-wasm.sh says what each has. */
export type Flavor = "full" | "compiler";
const FILES = { full: "telos.wasm", compiler: "telos-compiler.wasm" } as const;
const FLAVORS = ["full", "compiler"] as const;

export const artifactPath = (flavor: Flavor): string => join(ROOT, "artifacts", FILES[flavor]);
export const manifestPath = (flavor: Flavor): string => `${artifactPath(flavor)}.json`;
const builtPath = (flavor: Flavor): string => join(ROOT, "target", "wasm", FILES[flavor]);

/** What a build reads besides the Blood modules. */
const INPUTS = [
  "blood/package.lock",
  "blood/tools/build-wasm.sh",
  "blood/tools/wasm-ld.sh",
  "scripts/build-wasm.sh",
];

/**
 * Every Blood module but the tests: a superset of what the Wasm module links, so a change
 * to a command also makes an asset stale. The sources of lib/std/ are among them
 * (blood/modules/std_sources.blood, which a Blood test compares with lib/std/).
 */
function bloodFiles(): Array<string> {
  const out: Array<string> = [];
  const walk = (dir: string): void => {
    for (const entry of readdirSync(join(ROOT, dir), { withFileTypes: true })) {
      const path = `${dir}/${entry.name}`;
      if (entry.isDirectory()) {
        if (!entry.name.startsWith(".") && entry.name !== "out") walk(path);
      } else if (entry.name.endsWith(".blood") && !entry.name.endsWith("_tests.blood")) {
        out.push(path);
      }
    }
  };
  walk("blood");
  return out;
}

export interface Manifest {
  readonly file: string;
  readonly bytes: number;
  readonly sha256: string;
  /** The compiler that built it: `blood 0.0.20`. */
  readonly compiler: string;
  readonly host: string;
  readonly sources: {
    /** SHA-256 over every input file's path and contents, in path order. */
    readonly digest: string;
    readonly files: number;
  };
}

const sha256 = (data: Uint8Array | string): string =>
  createHash("sha256").update(data).digest("hex");

/** The digest of the build's inputs, and how many files it covers. */
export function sourceDigest(): { digest: string; files: number } {
  const files = [...new Set([...INPUTS, ...bloodFiles()])].sort();
  const hash = createHash("sha256");
  for (const file of files) {
    const data = readFileSync(join(ROOT, file));
    hash.update(`${file}\0${data.length}\0`);
    hash.update(data);
  }
  return { digest: hash.digest("hex"), files: files.length };
}

/** The module's name on the wasm-main release: one for each state of the sources. */
export const releaseName = (flavor: Flavor, digest: string = sourceDigest().digest): string =>
  FILES[flavor].replace(".wasm", `.${digest.slice(0, 16)}.wasm`);

const REBUILD = "mise run wasm:artifact";

/**
 * The artifact's bytes after checking them against the manifest and the manifest
 * against the sources. Throws, naming the fix, when either is out of date.
 */
export function verifiedArtifact(flavor: Flavor = "full"): {
  bytes: Uint8Array;
  manifest: Manifest;
} {
  const [artifact, manifest] = [artifactPath(flavor), manifestPath(flavor)];
  if (!existsSync(artifact) || !existsSync(manifest)) {
    throw new Error(`artifacts/${FILES[flavor]} or its manifest is missing: run ${REBUILD}`);
  }
  return verify(JSON.parse(readFileSync(manifest, "utf8")), readFileSync(artifact));
}

export function verify(
  manifest: Manifest,
  bytes: Uint8Array,
): { bytes: Uint8Array; manifest: Manifest } {
  const actual = sha256(bytes);
  if (actual !== manifest.sha256 || bytes.length !== manifest.bytes) {
    throw new Error(
      `artifacts/${manifest.file} (sha256 ${actual}) is not the module its manifest records (${manifest.sha256}): run ${REBUILD}`,
    );
  }
  const { digest } = sourceDigest();
  if (digest !== manifest.sources.digest) {
    throw new Error(
      `artifacts/${manifest.file} is stale: the Blood sources changed since it was built (${manifest.sources.digest.slice(0, 12)} -> ${digest.slice(0, 12)}). Run ${REBUILD}`,
    );
  }
  return { bytes, manifest };
}

// --- update and rebuild (need Blood) ---------------------------------------------

/** Where Blood's installer puts it, as scripts/build-wasm.sh looks for it. */
const BLOOD_ENV = {
  ...process.env,
  PATH: `${process.env["PATH"] ?? ""}:${homedir()}/.blood/bin`,
};

function build(flavor: Flavor): Uint8Array {
  execFileSync(join(ROOT, "scripts", "build-wasm.sh"), [flavor], {
    cwd: ROOT,
    stdio: ["ignore", "inherit", "inherit"],
  });
  return readFileSync(builtPath(flavor));
}

export function update(flavor: Flavor): Manifest {
  const bytes = build(flavor);
  const manifest: Manifest = {
    file: FILES[flavor],
    bytes: bytes.length,
    sha256: sha256(bytes),
    compiler:
      execFileSync("blood", ["--version"], { encoding: "utf8", env: BLOOD_ENV }).split(" (")[0] ??
      "",
    host: `${process.arch}-${process.platform}`,
    sources: sourceDigest(),
  };
  mkdirSync(join(ROOT, "artifacts"), { recursive: true });
  writeFileSync(artifactPath(flavor), bytes);
  writeFileSync(manifestPath(flavor), `${JSON.stringify(manifest, null, 2)}\n`);
  return manifest;
}

if (import.meta.main ?? process.argv[1] === fileURLToPath(import.meta.url)) {
  const [command, ...rest] = process.argv.slice(2);
  // Both modules, unless one is named.
  const named = FLAVORS.filter((flavor) => rest.includes(flavor));
  const flavors = named.length === 0 ? FLAVORS : named;
  try {
    if (command === "update") {
      for (const flavor of flavors) {
        const m = update(flavor);
        console.log(`artifacts/${m.file}  ${m.bytes} bytes  sha256 ${m.sha256}`);
      }
    } else if (command === "check") {
      for (const flavor of flavors) {
        const { manifest } = verifiedArtifact(flavor);
        if (rest.includes("--rebuild")) {
          const fresh = sha256(build(flavor));
          if (fresh !== manifest.sha256) {
            throw new Error(
              `a fresh build (sha256 ${fresh}) differs from artifacts/${manifest.file} (${manifest.sha256}) although the sources match. Blood's output depends on the directory it builds in, so compare only builds of one checkout (${manifest.host} built the artifact)`,
            );
          }
        }
        console.log(`artifacts/${manifest.file} is current (sha256 ${manifest.sha256})`);
      }
    } else {
      console.error(
        "usage: mise run wasm:artifact [full|compiler] | mise run wasm:check [--rebuild] [full|compiler]",
      );
      process.exitCode = 2;
    }
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
