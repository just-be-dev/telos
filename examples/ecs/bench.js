// How long a frame of bench.telos takes in compiled JavaScript, next to the same work written in JavaScript.
// Run with: mise run example:ecs:bench
import { execFileSync } from "node:child_process";
import { mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { TELOS } from "../../scripts/telos-command.ts";

// The balls after `frames` frames, as one number.
const objects = (count, frames) => {
  const balls = Array.from({ length: count }, (_, n) => ({
    x: (n % 640) * 256,
    y: (n % 300) * 256,
    dx: (n % 200) - 100,
    dy: n % 90,
    age: 0,
    falls: n % 2 === 0 ? 6 : undefined,
    light: n % 4 === 0 ? 8 : undefined,
  }));
  for (let frame = 0; frame < frames; frame++) {
    for (const b of balls)
      if (b.light !== undefined) {
        b.dx += Math.trunc(((300 - b.dx) * b.light) / 256);
        b.dy -= Math.trunc((b.dy * b.light) / 256);
      }
    for (const b of balls) if (b.falls !== undefined) b.dy += b.falls;
    for (const b of balls) {
      b.x += b.dx;
      b.y += b.dy;
    }
    for (const b of balls) if (b.y > 80000 && b.dy > 0) b.dy = -b.dy;
    for (const b of balls) b.age++;
  }
  return balls.reduce((sum, b) => (sum * 31 + b.x + b.y) % 1000003, 0);
};

/** What bitECS and others do: an array of numbers for each field. */
const arrays = (count, frames) => {
  const column = (fill) => Int32Array.from({ length: count }, (_, n) => fill(n));
  const x = column((n) => (n % 640) * 256);
  const y = column((n) => (n % 300) * 256);
  const dx = column((n) => (n % 200) - 100);
  const dy = column((n) => n % 90);
  const age = column(() => 0);
  const falls = column((n) => (n % 2 === 0 ? 6 : 0));
  const light = column((n) => (n % 4 === 0 ? 8 : 0));
  for (let frame = 0; frame < frames; frame++) {
    for (let n = 0; n < count; n++) {
      const share = light[n];
      if (share === 0) continue;
      dx[n] += Math.trunc(((300 - dx[n]) * share) / 256);
      dy[n] -= Math.trunc((dy[n] * share) / 256);
    }
    for (let n = 0; n < count; n++) dy[n] += falls[n];
    for (let n = 0; n < count; n++) {
      x[n] += dx[n];
      y[n] += dy[n];
    }
    for (let n = 0; n < count; n++) if (y[n] > 80000 && dy[n] > 0) dy[n] = -dy[n];
    for (let n = 0; n < count; n++) age[n]++;
  }
  let sum = 0;
  for (let n = 0; n < count; n++) sum = (sum * 31 + x[n] + y[n]) % 1000003;
  return sum;
};

const out = fileURLToPath(new URL("../../dist/ecs/bench.mjs", import.meta.url));
await mkdir(new URL(".", `file://${out}`), { recursive: true });
execFileSync(TELOS, [
  "compile",
  "--js",
  "--out",
  out,
  fileURLToPath(new URL("bench.telos", import.meta.url)),
]);
const program = await import(out);
const telos = (count, frames) => Number(program.run(BigInt(count), BigInt(frames)));

const runs = { Telos: telos, "JS objects": objects, "JS typed arrays": arrays };
const ends = Object.values(runs).map((run) => run(1000, 200));
if (new Set(ends).size !== 1) throw new Error(`They don't do the same: ${ends.join(", ")}`);

/** The best of a few, without what it takes to make the balls. */
const frameTime = (run, count) => {
  const frames = Math.max(20, Math.ceil(300_000 / count));
  run(count, 20);
  const best = (frames) =>
    Math.min(
      ...Array.from({ length: 4 }, () => {
        const start = performance.now();
        run(count, frames);
        return performance.now() - start;
      }),
    );
  return (best(frames) - best(0)) / frames;
};

console.table(
  Object.fromEntries(
    [1_000, 10_000, 30_000, 80_000].map((count) => [
      `${count} balls`,
      Object.fromEntries(
        Object.entries(runs).map(([name, run]) => [name, `${frameTime(run, count).toFixed(2)} ms`]),
      ),
    ]),
  ),
);
