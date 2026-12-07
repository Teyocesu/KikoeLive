// Bounded in-memory subtitle history (never persisted to disk).
// Strictly capped by both a 10-minute rolling window and a hard item ceiling
// so memory usage stays negligible even during multi-hour streams.

import type { Lang } from "./api";

export const HISTORY_TTL_MS = 10 * 60 * 1000;
export const HISTORY_MAX_ITEMS = 120;

export interface HistoryLine {
  seg: number;
  ja: string;
  text?: string;
  lang?: Lang;
  note?: string;
  tsMs: number;
}

export function pruneHistory(lines: HistoryLine[], nowMs: number): HistoryLine[] {
  const cutoff = nowMs - HISTORY_TTL_MS;
  const kept = lines.filter((l) => l.tsMs >= cutoff);
  return kept.length > HISTORY_MAX_ITEMS ? kept.slice(0, HISTORY_MAX_ITEMS) : kept;
}

export function pushTranscript(
  lines: HistoryLine[],
  seg: number,
  ja: string,
  nowMs: number,
): HistoryLine[] {
  const withoutDup = lines.filter((l) => l.seg !== seg);
  return pruneHistory([{ seg, ja, tsMs: nowMs }, ...withoutDup], nowMs);
}

export function applyTranslation(
  lines: HistoryLine[],
  seg: number,
  text: string,
  lang: Lang,
  nowMs: number,
): HistoryLine[] {
  const updated = lines.map((x) =>
    x.seg === seg ? { ...x, text, lang, note: undefined, tsMs: nowMs } : x,
  );
  return pruneHistory(updated, nowMs);
}

export function markSkipped(
  lines: HistoryLine[],
  seg: number,
  nowMs: number,
): HistoryLine[] {
  const updated = lines.map((x) =>
    x.seg === seg && !x.text ? { ...x, note: "skipped" } : x,
  );
  return pruneHistory(updated, nowMs);
}

export function markLanguageSwitch(
  lines: HistoryLine[],
  nextLang: Lang,
  nextLabel: string,
  nowMs: number,
): HistoryLine[] {
  const updated = lines
    .filter((x) => x.text !== undefined)
    .map((x) => (x.lang !== nextLang ? { ...x, note: nextLabel } : x));
  return pruneHistory(updated, nowMs);
}

export function formatLineForCopy(line: HistoryLine, showJapanese: boolean): string {
  if (showJapanese && line.text) {
    return `${line.ja}\n${line.text}`;
  }
  return line.text ?? line.ja;
}
