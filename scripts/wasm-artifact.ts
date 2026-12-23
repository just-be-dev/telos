// Build a release asset locally or verify it without Blood on the Projects runner.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export const ROOT = fileURLToPath(new URL("..", import.meta.url));
export const ARTIFACT = join(ROOT, "artifacts", "telos.wasm");
export const MANIFEST = join(ROOT, "artifacts", "telos.wasm.json");
const BUILT = join(ROOT, "target", "wasm", "telos.wasm");

/** What a build reads besides the Blood modules. */
const INPUTS = [
  "blood/package.lock",
  "blood/tools/build-wasm.sh",
  "blood/tools/wasm-ld.sh",
  "scripts/build-wasm.sh",
];

/**
 * Every Blood module but the tests: a superset of what the Wasm module links, so a change
 * to a command also makes an asset stale. The sources of std/ are among them
 * (blood/modules/std_sources.blood, which a Blood test compares with std/).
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
export const releaseName = (digest: string = sourceDigest().digest): string =>
  `telos.${digest.slice(0, 16)}.wasm`;

export const readManifest = (): Manifest => JSON.parse(readFileSync(MANIFEST, "utf8"));

const REBUILD = "mise run wasm:artifact";

/**
 * The artifact's bytes after checking them against the manifest and the manifest
 * against the sources. Throws, naming the fix, when either is out of date.
 */
export function verifiedArtifact(): { bytes: Uint8Array; manifest: Manifest } {
  if (!existsSync(ARTIFACT) || !existsSync(MANIFEST)) {
    throw new Error(`artifacts/telos.wasm or its manifest is missing: run ${REBUILD}`);
  }
  return verify(readManifest(), readFileSync(ARTIFACT));
}

export function verify(
  manifest: Manifest,
  bytes: Uint8Array,
): { bytes: Uint8Array; manifest: Manifest } {
  const actual = sha256(bytes);
  if (actual !== manifest.sha256 || bytes.length !== manifest.bytes) {
    throw new Error(
      `artifacts/telos.wasm (sha256 ${actual}) is not the module its manifest records (${manifest.sha256}): run ${REBUILD}`,
    );
  }
  const { digest } = sourceDigest();
  if (digest !== manifest.sources.digest) {
    throw new Error(
      `artifacts/telos.wasm is stale: the Blood sources changed since it was built (${manifest.sources.digest.slice(0, 12)} -> ${digest.slice(0, 12)}). Run ${REBUILD}`,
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

function build(): Uint8Array {
  execFileSync(join(ROOT, "scripts", "build-wasm.sh"), {
    cwd: ROOT,
    stdio: ["ignore", "inherit", "inherit"],
  });
  return readFileSync(BUILT);
}

export function update(): Manifest {
  const bytes = build();
  const manifest: Manifest = {
    file: "telos.wasm",
    bytes: bytes.length,
    sha256: sha256(bytes),
    compiler:
      execFileSync("blood", ["--version"], { encoding: "utf8", env: BLOOD_ENV }).split(" (")[0] ??
      "",
    host: `${process.arch}-${process.platform}`,
    sources: sourceDigest(),
  };
  mkdirSync(join(ROOT, "artifacts"), { recursive: true });
  writeFileSync(ARTIFACT, bytes);
  writeFileSync(MANIFEST, `${JSON.stringify(manifest, null, 2)}\n`);
  return manifest;
}

if (import.meta.main ?? process.argv[1] === fileURLToPath(import.meta.url)) {
  const [command, flag] = process.argv.slice(2);
  try {
    if (command === "update") {
      const m = update();
      console.log(`artifacts/telos.wasm  ${m.bytes} bytes  sha256 ${m.sha256}`);
    } else if (command === "check") {
      const { manifest } = verifiedArtifact();
      if (flag === "--rebuild") {
        const fresh = sha256(build());
        if (fresh !== manifest.sha256) {
          throw new Error(
            `a fresh build (sha256 ${fresh}) differs from artifacts/telos.wasm (${manifest.sha256}) although the sources match. Blood's output depends on the directory it builds in, so compare only builds of one checkout (${manifest.host} built the artifact)`,
          );
        }
      }
      console.log(`artifacts/telos.wasm is current (sha256 ${manifest.sha256})`);
    } else {
      console.error("usage: mise run wasm:artifact | mise run wasm:check [--rebuild]");
      process.exitCode = 2;
    }
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
