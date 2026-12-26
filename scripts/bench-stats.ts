// What bench-vm.ts and bench-lua.ts have in common, so that both sides of a comparison are
// read, timed and summed up alike.
import { tmpdir } from "node:os";
import { join } from "node:path";

/** One benchmark at a time on this machine, in any checkout: the file that whoever runs one holds. */
export const LOCK = join(tmpdir(), "telos-bench.lock");

/** Whether the process that wrote the lock file is there. */
export const alive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error instanceof Error && "code" in error && error.code === "EPERM";
  }
};

/** The `key: value` comments at the top of a workload, where a comment starts with `prefix`. */
export const headers = (text: string, prefix: string): Map<string, Array<string>> => {
  const out = new Map<string, Array<string>>();
  for (const line of text.split("\n")) {
    if (!line.startsWith(prefix)) break;
    const m = /^(\w[\w-]*):\s*(.*)$/.exec(line.slice(prefix.length).trim());
    if (m?.[1] !== undefined && m[2] !== undefined) out.set(m[1], [...(out.get(m[1]) ?? []), m[2]]);
  }
  return out;
};

export interface Stats {
  readonly runs: number;
  readonly median_ns: number;
  readonly min_ns: number;
  readonly max_ns: number;
  /** Median absolute deviation from the median, as a fraction of it. */
  readonly mad_fraction: number;
}

export const median = (samples: ReadonlyArray<number>): number => {
  const sorted = [...samples].sort((a, b) => a - b);
  const at = (i: number): number => sorted[i] ?? Number.NaN;
  const n = sorted.length;
  return n % 2 === 1 ? at((n - 1) / 2) : (at(n / 2 - 1) + at(n / 2)) / 2;
};

export const statsOf = (samples: ReadonlyArray<number>): Stats => {
  const sorted = [...samples].sort((a, b) => a - b);
  const middle = median(sorted);
  return {
    runs: sorted.length,
    median_ns: middle,
    min_ns: sorted[0] ?? Number.NaN,
    max_ns: sorted.at(-1) ?? Number.NaN,
    mad_fraction: middle === 0 ? 0 : median(sorted.map((s) => Math.abs(s - middle))) / middle,
  };
};

export const ms = (ns: number): string => (ns / 1e6).toFixed(3);
export const pct = (f: number): string => `${(100 * f).toFixed(1)}%`;
