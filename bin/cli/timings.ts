// purrbot timings: the numbers of GET /api/timings per oracle, p50 and p90.
import type { Timing } from "../../sdk";

export type Percentiles = { p50: number | null; p90: number | null };
export type TimingStats = { oracle: string; turns: number; failed: number; wait: Percentiles; wake: Percentiles; work: Percentiles; total: Percentiles; costUsd: number };

/** nearest rank: a number that was measured, never one between two */
export function percentiles(all: (number | null)[]): Percentiles {
  const xs = all.filter((x): x is number => x !== null).sort((a, b) => a - b);
  const at = (p: number) => (xs.length ? xs[Math.min(xs.length - 1, Math.max(0, Math.ceil(p * xs.length) - 1))] : null);
  return { p50: at(0.5), p90: at(0.9) };
}

/** most turns first */
export function timingStats(turns: Timing[]): TimingStats[] {
  const by = new Map<string, Timing[]>();
  for (const t of turns) by.set(t.oracle, [...(by.get(t.oracle) ?? []), t]);
  return [...by]
    .map(([oracle, ts]) => ({
      oracle,
      turns: ts.length,
      failed: ts.filter((t) => !t.ok).length,
      wait: percentiles(ts.map((t) => t.waitMs)),
      wake: percentiles(ts.map((t) => t.wakeMs)),
      work: percentiles(ts.map((t) => t.workMs)),
      total: percentiles(ts.map((t) => t.totalMs)),
      costUsd: ts.reduce((a, t) => a + (t.costUsd ?? 0), 0),
    }))
    .sort((a, b) => b.turns - a.turns || a.oracle.localeCompare(b.oracle));
}
