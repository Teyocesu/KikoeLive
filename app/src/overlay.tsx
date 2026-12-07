import { StrictMode, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ackAfterPaint, api, isTauriRuntime, LANG_LABEL, onApp, onPipeline,
  type Lang, type Settings,
} from "./api";
import "./overlay.css";

// Two-line subtitle: Japanese line and translation always strictly paired by
// segment ID so a late translation for an older segment can never appear under
// a newer Japanese line. After a language switch the old line is dimmed until
// the first line in the new language arrives. Everything fades after a pause.
const FADE_AFTER_MS = 7000;

function Overlay() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [lang, setLang] = useState<Lang>("en");
  const [ja, setJa] = useState<{ seg: number; text: string } | null>(null);
  const [tr, setTr] = useState<{ seg: number; text: string; lang: Lang } | null>(null);
  const [faded, setFaded] = useState(false);
  const langRef = useRef<Lang>("en");
  const showJaRef = useRef(true);
  const jaSegRef = useRef(0);
  const shownSeg = useRef(0);
  const fadeTimer = useRef<number | undefined>(undefined);

  const touch = () => {
    setFaded(false);
    window.clearTimeout(fadeTimer.current);
    fadeTimer.current = window.setTimeout(() => setFaded(true), FADE_AFTER_MS);
  };

  useEffect(() => {
    api.snapshot().then((s) => {
      setSettings(s.settings);
      showJaRef.current = s.settings.show_japanese;
      setLang(s.lang);
      langRef.current = s.lang;
    });
    const subs = [
      onApp((e) => {
        if (e.kind === "settings") {
          setSettings(e.settings);
          showJaRef.current = e.settings.show_japanese;
        }
        if (e.kind === "language") { setLang(e.lang); langRef.current = e.lang; }
      }),
      onPipeline((e) => {
        if (e.kind === "transcript") {
          if (e.seg_id >= jaSegRef.current) {
            jaSegRef.current = e.seg_id;
            setJa({ seg: e.seg_id, text: e.ja });
            touch();
          }
        }
        if (e.kind === "translation") {
          if (e.lang !== langRef.current || e.seg_id < shownSeg.current) return;
          shownSeg.current = e.seg_id;
          if (e.seg_id >= jaSegRef.current) {
            jaSegRef.current = e.seg_id;
            setJa({ seg: e.seg_id, text: e.ja });
          }
          setTr({ seg: e.seg_id, text: e.text, lang: e.lang });
          touch();
          if (!showJaRef.current || e.seg_id === jaSegRef.current) {
            ackAfterPaint(e.seg_id, e.lang);
          }
        }
        if (e.kind === "translation_skipped") {
          if (e.lang !== langRef.current) return;
          // Advance the high-water mark so an older in-flight translation cannot
          // later overwrite or appear under this skipped segment's Japanese line.
          if (e.seg_id >= shownSeg.current) {
            shownSeg.current = e.seg_id;
            setTr(null);
            touch();
          }
        }
        if (e.kind === "state" && e.state === "stopped") {
          setJa(null); setTr(null); jaSegRef.current = 0; shownSeg.current = 0;
        }
      }),
    ];
    return () => {
      window.clearTimeout(fadeTimer.current);
      subs.forEach((p) => p.then((u) => u()));
    };
  }, []);

  if (!settings) return null;
  const o = settings.overlay;
  // When Japanese is visible, never show a translation from a different segment.
  const activeTr = tr !== null && (!settings.show_japanese || ja === null || tr.seg === ja.seg) ? tr : null;
  const stale = activeTr !== null && activeTr.lang !== lang;
  const win = isTauriRuntime() ? getCurrentWindow() : null;

  return (
    <div
      className={`panel ${faded ? "faded" : ""} ${o.click_through ? "locked" : ""}`}
      style={{
        background: `rgba(14, 15, 18, ${o.opacity})`,
        fontSize: `${o.font_size}px`,
      }}
      onMouseDown={(e) => {
        if (!o.click_through && win && e.button === 0 && !(e.target as HTMLElement).closest("[data-nodrag]")) {
          void win.startDragging();
        }
      }}
    >
      {settings.show_japanese && (
        <div className="ja" lang="ja" key={ja ? `ja-${ja.seg}` : "ja-empty"}>
          {ja?.text ?? ""}
        </div>
      )}
      <div
        className={`tr ${stale ? "stale" : ""}`}
        lang={activeTr?.lang ?? lang}
        key={activeTr ? `tr-${activeTr.seg}-${activeTr.lang}` : "tr-empty"}
      >
        {activeTr?.text ?? (ja ? "" : <span className="idle">KikoeLive · {LANG_LABEL[lang]}</span>)}
        {stale && <span className="switching" data-nodrag>→ {LANG_LABEL[lang]}</span>}
      </div>

      {!o.click_through && (
        <>
          <button
            className="hide"
            data-nodrag
            title="Hide overlay"
            aria-label="Hide overlay"
            onClick={() => void api.updateSettings({ overlay: { ...o, visible: false } })}
          >
            <svg viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round">
              <path d="M3.5 3.5L10.5 10.5M10.5 3.5L3.5 10.5" />
            </svg>
          </button>

          <div
            className="grip"
            data-nodrag
            title="Resize"
            onMouseDown={(e) => {
              e.stopPropagation();
              if (win) void win.startResizeDragging("SouthEast");
            }}
          />
        </>
      )}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<StrictMode><Overlay /></StrictMode>);
