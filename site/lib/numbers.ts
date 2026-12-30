// The measured numbers (content/numbers.json) as the landing page shows them: the median of five
// runs, rounded as /numbers/ says.

import { decimal, LANG_INFO, type Lang } from "./langs.ts";

export type Timing = { line: string; runs_ms: number[] };
export type Numbers = {
  command: string;
  date: string;
  glint: string;
  machine: { model: string; chip: string; memory: string; os: string };
  open_100_mb: Timing;
  keystroke: Timing;
};

/** The median of the runs, or null when there are none. */
export function median(runs: number[]): number | null {
  if (runs.length === 0) return null;
  const sorted = [...runs].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

/** The time to open a file: `~` and seconds to one decimal, `~0.2 s` or «~0,2 с». */
export function openTime(timing: Timing, lang: Lang): string | null {
  const ms = median(timing.runs_ms);
  if (ms === null) return null;
  const seconds = (Math.round(ms / 100) / 10).toFixed(1);
  return `~${decimal(seconds, lang)} ${LANG_INFO[lang].s}`;
}

/** A keystroke: `~` and whole milliseconds, `~4 ms` or «~4 мс». */
export function keystrokeTime(timing: Timing, lang: Lang): string | null {
  const ms = median(timing.runs_ms);
  if (ms === null) return null;
  const whole = Math.max(1, Math.round(ms));
  return `~${whole} ${LANG_INFO[lang].ms}`;
}

/** A run as the numbers page lists it: milliseconds to two decimals. */
export function run(ms: number, lang: Lang): string {
  const text = ms.toFixed(2);
  return `${decimal(text, lang)} ${LANG_INFO[lang].ms}`;
}

/** Compare durations only. The offscreen test cannot measure display latency. */
export function frameComparison(numbers: Numbers, lang: Lang, s: { stat2_text: string; speed_display: string }) {
  const ms = median(numbers.keystroke.runs_ms);
  if (ms === null) return null;
  const interval = 1000 / 120;
  const machine = `Glint ${numbers.glint} · ${numbers.machine.chip}`;
  const text = `${run(ms, lang)} ${s.stat2_text} ${s.speed_display} ${run(interval, lang)}.`;
  return { ms, interval, machine, text };
}
