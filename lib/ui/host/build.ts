// Compiles the islands of a site for the browser ("telos-js/ui/build"), on Node or Bun. It runs `bun build`.
//
//   await buildIslands("site", { out: "site/public/islands", base: "/islands/" });
//
// Every site/islands/NAME.telos is an island, and its `main` is what the browser calls. They're checked and compiled as
// one program, so what two of them use is there once. The page gets NAME.HASH.telos.js for each island on it, and one file with
// what they share, and site/islands.telos.js tells the server where they are (`pages`, telos-js/ui).

import { execFileSync } from "node:child_process";
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import { WIRE } from "../../../src/remote.ts";
import { sourceName } from "../../../src/values.ts";
import { loadFile, watchSources, type CompileOptions } from "../../worker/build.ts";
import { decoderFor } from "./decoders.ts";
import type { IslandFiles, Manifest } from "./html.ts";

/** What `import ui` and `import ui/explore` find. */
export const uiModules: Readonly<Record<string, string>> = Object.freeze({
  ui: readFileSync(new URL("../telos/ui.telos", import.meta.url), "utf8"),
  "ui/explore": readFileSync(new URL("../telos/ui/explore.telos", import.meta.url), "utf8"),
});

export interface IslandsOptions extends Pick<CompileOptions, "modules" | "compiler"> {
  /** The folder for the files the browser loads. Those of an earlier build are deleted. */
  readonly out: string;
  /** Where the server serves that folder: "/islands/" unless given. */
  readonly base?: string;
  /**
   * Where the server answers what islands ask through std/remote: a path like "/ask", and `wireHandler` (telos-js/remote)
   * there. Without it an island can't ask.
   */
  readonly wire?: string;
  /** Build again whenever one of their files is saved. An error is only logged then. */
  readonly watch?: boolean;
}

const EXTENSION = ".telos";
const NAME = /^[a-z][A-Za-z0-9_]*$/;
/** What `bundle` calls a file, or called it when that was NAME.HASH.js. */
const BUILT = /^\w+\.[a-z0-9]{8}(\.telos)?\.js$/;
const host = (file: string): string => fileURLToPath(new URL(file, import.meta.url));

/** The islands of the site in `folder`. */
const islandsOf = (folder: string): ReadonlyArray<string> => {
  const names = readdirSync(join(folder, "islands"))
    .filter((file) => file.endsWith(EXTENSION))
    .map((file) => basename(file, EXTENSION))
    .toSorted();
  for (const name of names) {
    if (!NAME.test(name))
      throw new Error(`islands/${name}${EXTENSION} needs a name like a function's`);
  }
  return names;
};

/** Checks and compiles the islands in `folder`/islands, writes them to `out`, and gives and writes the manifest. */
export const buildIslands = async (folder: string, options: IslandsOptions): Promise<Manifest> => {
  const { manifest, sources } = await build(folder, options);
  if (options.watch === true)
    watchSources(sources, async () => (await build(folder, options)).sources);
  return manifest;
};

const build = async (
  folder: string,
  { modules, compiler, wire, ...options }: IslandsOptions,
): Promise<{ readonly manifest: Manifest; readonly sources: ReadonlyMap<string, string> }> => {
  const names = islandsOf(folder);
  // The program that has them all: `import islands/likes` is what the page writes too.
  const text = names
    .map((n, i) => `import islands/${n} as i${i}\n\nfn ${n}(props) {\n    i${i}.main(props)\n}\n`)
    .join("\n");
  const { value: compiled, sources } = await loadFile(
    join(folder, "the islands"),
    {
      text,
      modules: { ...uiModules, ...modules },
      ...(compiler === undefined ? {} : { compiler }),
    },
    (program) => {
      for (const name of names) {
        const needs = program.signature(name).requirements;
        const others = needs.filter((effect) => effect !== DOM && !(effect in ANSWERS));
        if (others.length > 0)
          throw new Error(
            `islands/${name}${EXTENSION} needs ${others.map(sourceName).join(" and ")}, and the browser only answers Dom, Wire and Wait`,
          );
        if (needs.includes(WIRE) && wire === undefined)
          throw new Error(
            `islands/${name}${EXTENSION} asks its server, so buildIslands needs to know where: { wire: "/ask" }`,
          );
      }
      return {
        ...program.entrypoints(names),
        needs: Object.fromEntries(names.map((n) => [n, program.signature(n).requirements])),
        contract: program.contract(names),
      };
    },
  );

  const work = mkdtempSync(join(tmpdir(), "telos-islands-"));
  try {
    const program = join(work, "program");
    mkdirSync(program);
    writeFileSync(join(program, "shared.telos.js"), compiled.shared);
    for (const { name, params } of compiled.contract.entries) {
      const [props] = params;
      if (props === undefined) throw new Error(`islands/${name}${EXTENSION} has no props`);
      const { functions, expression } = decoderFor(props.type, compiled.contract.types);
      const answers = Object.entries(ANSWERS).filter(([effect]) =>
        compiled.needs[name]?.includes(effect),
      );
      writeFileSync(join(program, `${name}.telos.js`), compiled.modules[name] ?? "");
      writeFileSync(
        join(work, `${name}.js`),
        `import * as m from "./program/shared.telos.js";\n` +
          `import "./program/${name}.telos.js";\n` +
          `import { wake } from ${JSON.stringify(host("wake.ts"))};\n` +
          answers.map(([, { imports }]) => imports).join("") +
          functions +
          `export default (root, missed) => wake(m, "${name}", ${expression}, root, missed, {` +
          answers.map(([, { table }]) => ` ...${table(wire)}`).join(",") +
          ` });\n`,
      );
    }
    cpSync(host("islands.ts"), join(work, `${START}.ts`));
    const manifest = bundle(work, names, options);
    writeFileSync(
      join(folder, "islands.telos.js"),
      `// buildIslands (telos-js/ui/build) wrote this.\nexport const manifest = ${JSON.stringify(manifest, null, 2)};\n`,
    );
    writeFileSync(
      join(folder, "islands.telos.d.ts"),
      `import type { Manifest } from "telos-js/ui";\nexport declare const manifest: Manifest;\n`,
    );
    return { manifest, sources };
  } finally {
    rmSync(work, { recursive: true });
  }
};

const DOM = "Dom@ui";

interface Answer {
  readonly imports: string;
  /** An expression for what answers the effect, `m` being the compiled module. */
  readonly table: (wire: string | undefined) => string;
}

/** What the browser answers besides `Dom`. An island only has the code for what it needs. */
const ANSWERS: Readonly<Record<string, Answer>> = {
  [WIRE]: {
    imports: `import { fetchWire } from ${JSON.stringify(host("../../../src/remote.ts"))};\n`,
    table: (wire) => `fetchWire(${JSON.stringify(wire)}, { classes: m })`,
  },
  Wait: {
    imports: `import { waits } from ${JSON.stringify(host("waits.ts"))};\n`,
    table: () => "waits(m)",
  },
};

/** No island can be called this. */
const START = "_start";

/** What this reads of the metadata that `bun build` writes. */
interface Outputs {
  readonly outputs: Readonly<
    Record<
      string,
      {
        readonly entryPoint?: string;
        readonly imports: ReadonlyArray<{ readonly path: string; readonly kind: string }>;
      }
    >
  >;
}

const bundle = (
  work: string,
  names: ReadonlyArray<string>,
  options: Pick<IslandsOptions, "out" | "base">,
): Manifest => {
  const base = options.base ?? "/islands/";
  const outdir = join(work, "out");
  const metafile = join(work, "meta.json");
  const entries = [`${START}.ts`, ...names.map((name) => `${name}.js`)];
  const flags = ["--target=browser", "--format=esm", "--minify", "--splitting"];
  const naming = [
    "--entry-naming=[name].[hash].telos.[ext]",
    "--chunk-naming=shared.[hash].telos.[ext]",
  ];
  execFileSync(
    "bun",
    ["build", ...entries, ...flags, ...naming, `--outdir=${outdir}`, `--metafile=${metafile}`],
    { cwd: work, stdio: ["ignore", "ignore", "inherit"] },
  );
  const { outputs }: Outputs = JSON.parse(readFileSync(metafile, "utf8"));
  const files = new Map<string, IslandFiles>();
  for (const [file, { entryPoint, imports }] of Object.entries(outputs)) {
    if (entryPoint === undefined) continue;
    const needs = imports.filter((i) => i.kind === "import-statement").map((i) => basename(i.path));
    files.set(basename(entryPoint).replace(/\.[jt]s$/, ""), {
      src: base + basename(file),
      needs: needs.map((need) => base + need),
    });
  }
  const start = files.get(START);
  if (start === undefined) throw new Error("bun build wrote nothing that starts the islands");
  files.delete(START);
  mkdirSync(options.out, { recursive: true });
  for (const file of readdirSync(options.out))
    if (BUILT.test(file)) rmSync(join(options.out, file));
  cpSync(outdir, options.out, { recursive: true });
  return { start: start.src, islands: Object.fromEntries(files) };
};
