// The std/cli host adapter end to end: scripts/cli-app.ts run as a process on
// examples/cli/calc.telos, checking what reaches stdout, stderr and the exit status.
// The parsing itself is tested in Telos (test/std/cli.telos).

import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const SCRIPT = fileURLToPath(new URL("../scripts/cli-app.ts", import.meta.url));
const CALC = fileURLToPath(new URL("../examples/cli/calc.telos", import.meta.url));

const app = (file: string, ...args: Array<string>) => {
  const r = spawnSync(process.execPath, [SCRIPT, file, ...args], {
    encoding: "utf8",
    timeout: 60_000,
  });
  return { status: r.status, stdout: r.stdout, stderr: r.stderr };
};

const calc = (...args: Array<string>) => app(CALC, ...args);

// Each case starts up to three Node processes that load the Wasm module and check
// std/cli (about 1 s each on an idle machine, over 4 s each while the other suites
// load Wasm in parallel), so Vitest's 5 s default is too short. A hung process is
// still cut off by spawnSync's own timeout above.
describe("telos:app with examples/cli/calc.telos", { timeout: 60_000 }, () => {
  it("runs a command and exits 0", () => {
    expect(calc("sum", "1", "2", "3")).toEqual({ status: 0, stdout: "6\n", stderr: "" });
    expect(calc("-v", "pow", "2", "64")).toEqual({
      status: 0,
      stdout: "2^64 = 18446744073709551616\n",
      stderr: "",
    });
    expect(calc("-v", "sum", "1", "2").stdout).toBe("1 + 2 = 3\n");
    expect(calc("-v", "sum").stdout).toBe("0\n");
    expect(calc("range", "1", "10", "-s3", "--separator=,").stdout).toBe("1,4,7,10\n");
  });

  it("passes arguments as plain strings, shell quoting intact", () => {
    expect(calc("range", "1", "3", "--separator", " and ").stdout).toBe("1 and 2 and 3\n");
    expect(calc("sum", "--", "-5", "2").stdout).toBe("-3\n");
  });

  it("prints help and the version on stdout with status 0", () => {
    const help = calc("--help");
    expect(help.status).toBe(0);
    expect(help.stderr).toBe("");
    expect(help.stdout).toContain("Usage: calc [OPTIONS] <COMMAND>");
    expect(help.stdout).toContain("  range  Count from <first> to <last>");
    expect(calc("--version")).toEqual({ status: 0, stdout: "calc 1.0.0\n", stderr: "" });
  });

  it("reports a usage error on stderr with status 2", () => {
    const r = calc("pow", "2", "x");
    expect(r.status).toBe(2);
    expect(r.stdout).toBe("");
    expect(r.stderr).toBe(
      "error: invalid value 'x' for '<exponent>': expected a whole number\n\n" +
        "Usage: calc pow [OPTIONS] <base> <exponent>\n\n" +
        "For more information, try 'calc pow --help'.\n",
    );
    expect(calc("rang").stderr).toContain("unrecognized command 'rang'; did you mean 'range'?");
    expect(calc().stderr).toContain("error: a command is required");
  });

  it("lets a handler fail with its own status", () => {
    expect(calc("pow", "2", "-1")).toEqual({
      status: 1,
      stdout: "",
      stderr: "error: the exponent must not be negative, got -1\n",
    });
  });

  it("refuses an app that cannot run", () => {
    const dir = mkdtempSync(join(tmpdir(), "telos-app-"));
    const file = (name: string, text: string) => {
      const path = join(dir, name);
      writeFileSync(path, text);
      return path;
    };
    expect(app(file("bad.telos", "fn main(a: List<String>) -> Int { x }\n")).status).toBe(1);
    expect(app(file("int.telos", "fn main(a: List<String>) -> Int { 1 }\n")).status).toBe(70);
    expect(app(file("none.telos", "fn main() -> Int { 1 }\n"), "a").status).toBe(64);
    expect(app(join(dir, "missing.telos")).status).toBe(1);
    expect(spawnSync(process.execPath, [SCRIPT], { encoding: "utf8" }).status).toBe(64);
  });
});
