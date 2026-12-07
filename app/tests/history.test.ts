import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  HISTORY_MAX_ITEMS,
  HISTORY_TTL_MS,
  applyTranslation,
  formatLineForCopy,
  markLanguageSwitch,
  markSkipped,
  pruneHistory,
  pushTranscript,
  type HistoryLine,
} from "../src/history.ts";

describe("bounded 10-minute in-memory subtitle history", () => {
  it("expires lines strictly older than 10 minutes while keeping newer ones", () => {
    const t0 = 1_000_000;
    let lines: HistoryLine[] = [];
    lines = pushTranscript(lines, 1, "古いセリフ", t0);
    lines = pushTranscript(lines, 2, "新しいセリフ", t0 + 60_000);

    // At t0 + 10min - 1ms: both kept.
    assert.equal(pruneHistory(lines, t0 + HISTORY_TTL_MS - 1).length, 2);

    // At t0 + 10min + 1ms: seg 1 expired, seg 2 kept.
    const pruned = pruneHistory(lines, t0 + HISTORY_TTL_MS + 1);
    assert.equal(pruned.length, 1);
    assert.equal(pruned[0].seg, 2);
  });

  it("enforces hard item ceiling even within the 10-minute window", () => {
    const t0 = 5_000_000;
    let lines: HistoryLine[] = [];
    for (let i = 1; i <= HISTORY_MAX_ITEMS + 30; i++) {
      lines = pushTranscript(lines, i, `行${i}`, t0 + i * 1000);
    }
    assert.equal(lines.length, HISTORY_MAX_ITEMS);
    assert.equal(lines[0].seg, HISTORY_MAX_ITEMS + 30);
    assert.equal(lines[lines.length - 1].seg, 31);
  });

  it("updates translations, marks skipped lines, and cleans in-flight lines on language switch", () => {
    const t0 = 2_000_000;
    let lines: HistoryLine[] = [];
    lines = pushTranscript(lines, 1, "おはよう", t0);
    lines = applyTranslation(lines, 1, "Good morning", "en", t0 + 300);
    lines = pushTranscript(lines, 2, "テスト", t0 + 1000);
    lines = markSkipped(lines, 2, t0 + 1200);
    assert.equal(lines[0].note, "skipped");

    // Switching language drops untranslated seg 2 and annotates seg 1.
    lines = markLanguageSwitch(lines, "es", "Español", t0 + 2000);
    assert.equal(lines.length, 1);
    assert.equal(lines[0].seg, 1);
    assert.equal(lines[0].note, "Español");
  });

  it("formats lines cleanly for clipboard copy", () => {
    const line: HistoryLine = { seg: 1, ja: "おはよう", text: "Good morning", lang: "en", tsMs: 0 };
    assert.equal(formatLineForCopy(line, true), "おはよう\nGood morning");
    assert.equal(formatLineForCopy(line, false), "Good morning");
    assert.equal(formatLineForCopy({ seg: 2, ja: "テスト", tsMs: 0 }, true), "テスト");
  });
});
