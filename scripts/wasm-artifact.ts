// The committed Telos Wasm module (artifacts/telos.wasm) and its freshness guard.
//
// The Projects runner that builds the site has Bun but no Cargo, so the browser
// REPL ships a module built here and committed with a manifest
// (artifacts/telos.wasm.json): its size and SHA-256, the toolchain, and a digest
// of every input of the build (the Rust sources of telos-wasm's local crates,
// the standard library's Telos sources std/*.telos that telos-modules compiles in,
// Cargo.toml, Cargo.lock, rust-toolchain.toml and scripts/build-wasm.sh).
//
//   mise run wasm:artifact             rebuild with scripts/build-wasm.sh, copy, record
//   mise run wasm:check                the artifact matches its manifest and the sources
//   mise run wasm:check --rebuild      ...and a fresh build has the same bytes
//
// `check` needs no Cargo: the site build (site/build.ts) runs it and refuses to
// publish a module older than the Rust sources. After a change under crates/ or std/
// (or a merge of one), run `update` and commit both files.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

export const ROOT = fileURLToPath(new URL("..", import.meta.url));
export const ARTIFACT = join(ROOT, "artifacts", "telos.wasm");
export const MANIFEST = join(ROOT, "artifacts", "telos.wasm.json");
const BUILT = join(ROOT, "target", "wasm", "telos.wasm");

/** Workspace files every build reads, besides the crates. */
const ROOT_INPUTS = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "scripts/build-wasm.sh"];

/** The standard library sources telos-modules bundles with `include_str!`. */
const stdFiles = (): Array<string> =>
  readdirSync(join(ROOT, "std"))
    .filter((name) => name.endsWith(".telos"))
    .map((name) => `std/${name}`);

export interface Manifest {
  readonly file: string;
  readonly bytes: number;
  readonly sha256: string;
  readonly rustc: string;
  readonly host: string;
  readonly sources: {
    /** SHA-256 over every input file's path and contents, in path order. */
    readonly digest: string;
    /** The local crates the module is built from (telos-wasm's dependency closure). */
    readonly crates: ReadonlyArray<string>;
    readonly files: number;
  };
}

const sha256 = (data: Uint8Array | string): string =>
  createHash("sha256").update(data).digest("hex");

const posix = (path: string): string => path.split(sep).join("/");

/** A crate's build inputs: its manifest, a build script, and everything under src/. */
function crateFiles(crate: string): Array<string> {
  const dir = join(ROOT, crate);
  const out: Array<string> = [];
  for (const name of ["Cargo.toml", "build.rs"]) {
    if (existsSync(join(dir, name))) out.push(posix(join(crate, name)));
  }
  const walk = (d: string): void => {
    for (const entry of readdirSync(d)) {
      const path = join(d, entry);
      if (statSync(path).isDirectory()) walk(path);
      else out.push(posix(relative(ROOT, path)));
    }
  };
  if (existsSync(join(dir, "src"))) walk(join(dir, "src"));
  return out;
}

/** The digest of the build's inputs for `crates`, and how many files it covers. */
export function sourceDigest(crates: ReadonlyArray<string>): { digest: string; files: number } {
  const files = [...ROOT_INPUTS, ...stdFiles(), ...crates.flatMap(crateFiles)].sort();
  const hash = createHash("sha256");
  for (const file of files) {
    const data = readFileSync(join(ROOT, file));
    hash.update(`${file}\0${data.length}\0`);
    hash.update(data);
  }
  return { digest: hash.digest("hex"), files: files.length };
}

export const readManifest = (): Manifest => JSON.parse(readFileSync(MANIFEST, "utf8"));

const REBUILD = "mise run wasm:artifact, then commit artifacts/";

/**
 * The artifact's bytes after checking them against the manifest and the manifest
 * against the sources. Throws, naming the fix, when either is out of date.
 */
export function verifiedArtifact(): { bytes: Uint8Array; manifest: Manifest } {
  if (!existsSync(ARTIFACT) || !existsSync(MANIFEST)) {
    throw new Error(`artifacts/telos.wasm or its manifest is missing: run ${REBUILD}`);
  }
  const manifest = readManifest();
  const bytes = readFileSync(ARTIFACT);
  const actual = sha256(bytes);
  if (actual !== manifest.sha256 || bytes.length !== manifest.bytes) {
    throw new Error(
      `artifacts/telos.wasm (sha256 ${actual}) is not the module its manifest records (${manifest.sha256}): run ${REBUILD}`,
    );
  }
  const { digest } = sourceDigest(manifest.sources.crates);
  if (digest !== manifest.sources.digest) {
    throw new Error(
      `artifacts/telos.wasm is stale: the Rust sources changed since it was built (${manifest.sources.digest.slice(0, 12)} -> ${digest.slice(0, 12)}). Run ${REBUILD}`,
    );
  }
  return { bytes, manifest };
}

// --- update and rebuild (need Cargo) ---------------------------------------------

const run = (cmd: string, args: ReadonlyArray<string>): string =>
  execFileSync(cmd, args, { cwd: ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });

interface Metadata {
  readonly packages: ReadonlyArray<{
    readonly id: string;
    readonly name: string;
    readonly source: string | null;
    readonly manifest_path: string;
  }>;
  readonly resolve: {
    readonly nodes: ReadonlyArray<{
      readonly id: string;
      readonly deps: ReadonlyArray<{
        readonly pkg: string;
        readonly dep_kinds: ReadonlyArray<{ readonly kind: string | null }>;
      }>;
    }>;
  };
}

/** telos-wasm and the local crates it depends on (normal dependencies, for wasm32). */
function localClosure(): Array<string> {
  const meta: Metadata = JSON.parse(
    run("cargo", [
      "metadata",
      "--format-version",
      "1",
      "--locked",
      "--filter-platform",
      "wasm32-unknown-unknown",
    ]),
  );
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const root = meta.packages.find((p) => p.name === "telos-wasm" && p.source === null);
  if (root === undefined) throw new Error("cargo metadata has no telos-wasm");
  const seen = new Set<string>();
  const todo = [root.id];
  for (let id = todo.pop(); id !== undefined; id = todo.pop()) {
    if (seen.has(id)) continue;
    seen.add(id);
    for (const dep of nodes.get(id)?.deps ?? []) {
      if (dep.dep_kinds.some((k) => k.kind === null)) todo.push(dep.pkg);
    }
  }
  return [...seen]
    .map((id) => byId.get(id))
    .filter((p) => p !== undefined && p.source === null)
    .map((p) => posix(relative(ROOT, join(p?.manifest_path ?? "", ".."))))
    .sort();
}

function build(): Uint8Array {
  execFileSync(join(ROOT, "scripts", "build-wasm.sh"), {
    cwd: ROOT,
    stdio: ["ignore", "inherit", "inherit"],
  });
  return readFileSync(BUILT);
}

function update(): Manifest {
  const bytes = build();
  const crates = localClosure();
  const toolchain = readFileSync(join(ROOT, "rust-toolchain.toml"), "utf8");
  const rustc = /^channel = "(.*)"$/m.exec(toolchain)?.[1] ?? "unknown";
  const host = /^host: (.*)$/m.exec(run("rustc", ["-vV"]))?.[1] ?? "unknown";
  const manifest: Manifest = {
    file: "telos.wasm",
    bytes: bytes.length,
    sha256: sha256(bytes),
    rustc,
    host,
    sources: { ...sourceDigest(crates), crates },
  };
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
            `a fresh build (sha256 ${fresh}) differs from artifacts/telos.wasm (${manifest.sha256}) although the sources match: the build is not reproducible on this host (${manifest.host} built the artifact)`,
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
