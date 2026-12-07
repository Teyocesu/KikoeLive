// Pure subtitle state reducer for the floating overlay window.
// Kept framework-free so every segment-ordering and language-switch invariant
// can be tested deterministically without mounting a WebView.

import type { Lang, PipelineEvent } from "./api";

export interface OverlayJa {
  seg: number;
  text: string;
}

export interface OverlayTr {
  seg: number;
  text: string;
  lang: Lang;
}

export interface OverlayState {
  ja: OverlayJa | null;
  tr: OverlayTr | null;
  jaSeg: number;
  shownSeg: number;
}

export interface OverlayStep {
  state: OverlayState;
  touch: boolean;
  ack: { seg: number; lang: Lang } | null;
}

export function initialOverlayState(): OverlayState {
  return { ja: null, tr: null, jaSeg: 0, shownSeg: 0 };
}

export function reduceOverlayEvent(
  state: OverlayState,
  e: PipelineEvent,
  activeLang: Lang,
  showJapanese: boolean,
): OverlayStep {
  if (e.kind === "transcript") {
    if (e.seg_id < state.jaSeg) {
      return { state, touch: false, ack: null };
    }
    return {
      state: { ...state, jaSeg: e.seg_id, ja: { seg: e.seg_id, text: e.ja } },
      touch: true,
      ack: null,
    };
  }

  if (e.kind === "translation") {
    if (e.lang !== activeLang || e.seg_id < state.shownSeg) {
      return { state, touch: false, ack: null };
    }
    const nextJaSeg = e.seg_id >= state.jaSeg ? e.seg_id : state.jaSeg;
    const nextJa = e.seg_id >= state.jaSeg ? { seg: e.seg_id, text: e.ja } : state.ja;
    const nextState: OverlayState = {
      ja: nextJa,
      tr: { seg: e.seg_id, text: e.text, lang: e.lang },
      jaSeg: nextJaSeg,
      shownSeg: e.seg_id,
    };
    const displayed = !showJapanese || e.seg_id === nextJaSeg;
    return {
      state: nextState,
      touch: true,
      ack: displayed ? { seg: e.seg_id, lang: e.lang } : null,
    };
  }

  if (e.kind === "translation_skipped") {
    if (e.lang !== activeLang || e.seg_id < state.shownSeg) {
      return { state, touch: false, ack: null };
    }
    return {
      state: { ...state, shownSeg: e.seg_id, tr: null },
      touch: true,
      ack: null,
    };
  }

  if (e.kind === "state" && e.state === "stopped") {
    return { state: initialOverlayState(), touch: false, ack: null };
  }

  return { state, touch: false, ack: null };
}

/**
 * Return the translation line that is safe to render.
 * When `showJapanese` is enabled, a translation whose segment ID differs from
 * the visible Japanese line is suppressed so mismatched lines can never pair.
 */
export function visibleTranslation(state: OverlayState, showJapanese: boolean): OverlayTr | null {
  if (state.tr === null) return null;
  if (!showJapanese || state.ja === null || state.tr.seg === state.ja.seg) {
    return state.tr;
  }
  return null;
}
