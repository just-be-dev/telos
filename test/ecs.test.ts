// The entity component system of examples/ecs: its own tests, what the checker says when a component isn't kept, and
// the page with the meadow in a browser.
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { describe, expect, it } from "vitest";
import { TELOS } from "../scripts/telos-command.ts";
import { CHROME, openChrome } from "./support/chrome.ts";

const root = fileURLToPath(new URL("..", import.meta.url));
const example = join(root, "examples/ecs");

describe("examples/ecs", () => {
  it("passes its own tests", () => {
    expect(execFileSync(TELOS, ["test", example], { encoding: "utf8" })).toContain(
      "8 passed, 0 failed",
    );
  });

  it("doesn't check when a system's component isn't kept", () => {
    const folder = mkdtempSync(join(tmpdir(), "telos-ecs-"));
    try {
      cpSync(join(example, "ecs.telos"), join(folder, "ecs.telos"));
      const file = join(folder, "meadow.telos");
      const text = readFileSync(join(example, "meadow.telos"), "utf8");
      const kept = "        <- component(velocity)\n";
      expect(text).toContain(kept);
      writeFileSync(file, text.replace(kept, ""));
      const { status, stdout } = spawnSync(TELOS, ["check", file], { encoding: "utf8" });
      expect(status).toBe(1);
      expect(stdout).toContain("requires { Stage, Writes<Velocity>, Reads<Velocity> }");
    } finally {
      rmSync(folder, { recursive: true });
    }
  });

  it.skipIf(CHROME === undefined)(
    "draws the meadow and sets off a rocket where someone clicks",
    async () => {
      execFileSync("bun", [join(example, "build.ts")]);
      const chrome = await openChrome(1000, 700);
      try {
        await chrome.goto(pathToFileURL(join(root, "dist/ecs/index.html")).href);
        // More dots than the 160 blades of grass and the rockets: one burst.
        await chrome.until(
          `parseInt(document.querySelector("output").value) > 200`,
          "a rocket that bursts",
        );
        await chrome.click("#rain");
        await chrome.click("canvas");
        await chrome.until(`document.querySelector("#rain").checked`, "rain");
        const colors = await chrome.page<number>(`(() => {
          const canvas = document.querySelector("canvas");
          const { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
          const seen = new Set();
          for (let i = 0; i < data.length; i += 4) seen.add((data[i] << 16) | (data[i + 1] << 8) | data[i + 2]);
          return seen.size;
        })()`);
        expect(colors).toBeGreaterThan(100);
        expect(chrome.problems).toEqual([]);
      } finally {
        await chrome.close();
      }
    },
    60_000,
  );
});
