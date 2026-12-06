import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  initialOverlayState,
  reduceOverlayEvent,
  visibleTranslation,
} from "../src/overlayState.ts";
import {
  MAX_GLOSSARY_ENTRIES,
  removeGlossaryEntry,
  upsertGlossary,
} from "../src/glossary.ts";
import type { GlossaryEntry, PipelineEvent } from "../src/api.ts";

const transcript = (seg_id: number, ja: string): PipelineEvent => ({
  kind: "transcript",
  seg_id,
  ja,
  start_ms: seg_id * 1000,
  end_ms: seg_id * 1000 + 800,
});

const translation = (seg_id: number, lang: "en" | "es", ja: string, text: string): PipelineEvent => ({
  kind: "translation",
  seg_id,
  lang,
  epoch: 1,
  ja,
  text,
});

const skipped = (seg_id: number, lang: "en" | "es", reason = "stale"): PipelineEvent => ({
  kind: "translation_skipped",
  seg_id,
  lang,
  reason,
});

describe("overlayState segment pairing invariants", () => {
  it("pairs transcript and translation for the same segment and emits UI ack", () => {
    let s = initialOverlayState();
    let step = reduceOverlayEvent(s, transcript(1, "おはよう"), "en", true);
    s = step.state;
    assert.equal(s.ja?.seg, 1);
    assert.equal(visibleTranslation(s, true), null);
    assert.equal(step.ack, null);

    step = reduceOverlayEvent(s, translation(1, "en", "おはよう", "Good morning"), "en", true);
    s = step.state;
    assert.equal(visibleTranslation(s, true)?.text, "Good morning");
    assert.deepEqual(step.ack, { seg: 1, lang: "en" });
  });

  it("PR #1 #2 regression: skipped segment B permanently blocks late translation A from pairing under B", () => {
    let s = initialOverlayState();
    // Transcript A arrives, then transcript B arrives while A is still translating.
    s = reduceOverlayEvent(s, transcript(1, "ラインA"), "en", true).state;
    s = reduceOverlayEvent(s, transcript(2, "ラインB"), "en", true).state;
    assert.equal(s.ja?.seg, 2);

    // B is skipped before A finishes.
    s = reduceOverlayEvent(s, skipped(2, "en", "falling behind"), "en", true).state;
    assert.equal(s.shownSeg, 2);
    assert.equal(visibleTranslation(s, true), null);

    // Late translation for A arrives after B was skipped: MUST be rejected.
    const late = reduceOverlayEvent(s, translation(1, "en", "ラインA", "Line A"), "en", true);
    assert.equal(late.touch, false);
    assert.equal(late.ack, null);
    assert.equal(late.state.ja?.seg, 2);
    assert.equal(visibleTranslation(late.state, true), null);
  });

  it("never rolls Japanese backwards when late translation A arrives after transcript B", () => {
    let s = initialOverlayState();
    s = reduceOverlayEvent(s, transcript(1, "ラインA"), "en", true).state;
    s = reduceOverlayEvent(s, transcript(2, "ラインB"), "en", true).state;

    // Late translation A arrives while ja is already showing B.
    const step = reduceOverlayEvent(s, translation(1, "en", "ラインA", "Line A"), "en", true);
    s = step.state;
    assert.equal(s.ja?.seg, 2, "Japanese line must remain on segment 2");
    assert.equal(visibleTranslation(s, true), null, "mismatched translation is hidden when Japanese is visible");
    assert.equal(step.ack, null, "hidden translation must not emit UI paint ack");

    // When Japanese is hidden, segment 1's translation is still safe to render.
    assert.equal(visibleTranslation(s, false)?.text, "Line A");

    // Once B's translation arrives, both lines pair cleanly and ack fires.
    const stepB = reduceOverlayEvent(s, translation(2, "en", "ラインB", "Line B"), "en", true);
    assert.equal(visibleTranslation(stepB.state, true)?.text, "Line B");
    assert.deepEqual(stepB.ack, { seg: 2, lang: "en" });
  });

  it("ignores translations and skips from the inactive language after a language switch", () => {
    let s = initialOverlayState();
    s = reduceOverlayEvent(s, transcript(5, "こんにちは"), "en", true).state;
    s = reduceOverlayEvent(s, translation(5, "en", "こんにちは", "Hello"), "en", true).state;

    // User switches active language to Spanish ("es").
    // A late EN skip for seg 5 or seg 6 must NOT clear the displayed subtitle or advance shownSeg for ES.
    const skipOld = reduceOverlayEvent(s, skipped(6, "en"), "es", true);
    assert.equal(skipOld.touch, false);
    assert.equal(skipOld.state.tr?.text, "Hello");
    assert.equal(skipOld.state.shownSeg, 5);

    // An EN translation arriving while activeLang is ES is ignored.
    const lateEn = reduceOverlayEvent(s, translation(6, "en", "テスト", "Test"), "es", true);
    assert.equal(lateEn.touch, false);

    // New ES translation for seg 5 (same seg, new lang) is accepted and replaces EN cleanly.
    const es5 = reduceOverlayEvent(s, translation(5, "es", "こんにちは", "Hola"), "es", true);
    assert.equal(visibleTranslation(es5.state, true)?.text, "Hola");
    assert.deepEqual(es5.ack, { seg: 5, lang: "es" });
  });

  it("resets all overlay state when pipeline stops", () => {
    let s = initialOverlayState();
    s = reduceOverlayEvent(s, transcript(10, "お疲れ"), "es", true).state;
    s = reduceOverlayEvent(s, translation(10, "es", "お疲れ", "Buen trabajo"), "es", true).state;
    const stopped = reduceOverlayEvent(s, { kind: "state", state: "stopped" }, "es", true);
    assert.deepEqual(stopped.state, initialOverlayState());
  });
});

describe("glossary scoped upsert and remove helpers", () => {
  it("deduplicates by (source, scope) so EN and ES can hold distinct translations", () => {
    let list: GlossaryEntry[] = [];
    list = upsertGlossary(list, " 切り抜き ", " clip ", "en")!;
    list = upsertGlossary(list, "切り抜き", "recorte", "es")!;
    list = upsertGlossary(list, "時オカ", "Ocarina of Time", "both")!;
    assert.equal(list.length, 3);

    // Updating the ES entry replaces only ES, leaving EN untouched.
    list = upsertGlossary(list, "切り抜き", "clip corto", "es")!;
    assert.equal(list.length, 3);
    assert.equal(list.find((e) => e.source === "切り抜き" && e.lang === "en")?.target, "clip");
    assert.equal(list.find((e) => e.source === "切り抜き" && e.lang === "es")?.target, "clip corto");

    // Removing EN leaves ES intact.
    list = removeGlossaryEntry(list, "切り抜き", "en");
    assert.equal(list.length, 2);
    assert.equal(list.some((e) => e.source === "切り抜き" && e.lang === "es"), true);
  });

  it("rejects blank entries and enforces the 40-entry cap", () => {
    assert.equal(upsertGlossary([], "   ", "val", "both"), null);
    assert.equal(upsertGlossary([], "src", "   ", "both"), null);
    let list: GlossaryEntry[] = [];
    for (let i = 0; i < MAX_GLOSSARY_ENTRIES + 5; i++) {
      list = upsertGlossary(list, `語${i}`, `T${i}`, "both")!;
    }
    assert.equal(list.length, MAX_GLOSSARY_ENTRIES);
  });
});
