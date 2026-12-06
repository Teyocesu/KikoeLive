//! Local settings (one JSON file in the user's config directory). Nothing here
//! leaves the machine. Transcripts and audio are never stored.

use std::collections::HashMap;
use std::path::PathBuf;

use kikoe_core::lang::TargetLanguage;
use kikoe_core::models::{DEFAULT_ASR_ID, VerifiedRecord};
use kikoe_core::translate::GlossaryEntry;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaySettings {
    pub visible: bool,
    /// Background opacity 0.0 - 1.0.
    pub opacity: f32,
    /// Translated line size in px; the Japanese line is drawn at 60 %.
    pub font_size: u32,
    /// Pass mouse clicks through the overlay so streams/games underneath aren't interrupted.
    pub click_through: bool,
    /// Last saved logical window position and size (validated against monitors on startup).
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            visible: true,
            opacity: 0.72,
            font_size: 30,
            click_through: false,
            x: None,
            y: None,
            width: None,
            height: None,
        }
    }
}

/// Logical monitor bounds `(x, y, width, height)` used to ensure a restored
/// overlay window is never stranded off-screen after display changes.
#[derive(Clone, Copy, Debug)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl OverlaySettings {
    /// Returns validated `(x, y, width, height)` only if the saved overlay has a
    /// sensible size and at least 80x40 logical px intersect an active monitor.
    pub fn validated_bounds(&self, monitors: &[LogicalRect]) -> Option<LogicalRect> {
        let (x, y, w, h) = (self.x?, self.y?, self.width?, self.height?);
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return None;
        }
        if !(320.0..=3840.0).contains(&w) || !(80.0..=1200.0).contains(&h) {
            return None;
        }
        let visible = monitors.iter().any(|m| {
            let ix = (x + w).min(m.x + m.width) - x.max(m.x);
            let iy = (y + h).min(m.y + m.height) - y.max(m.y);
            ix >= 80.0 && iy >= 40.0
        });
        visible.then_some(LogicalRect { x, y, width: w, height: h })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub target_language: TargetLanguage,
    pub show_japanese: bool,
    /// `None` follows the OS default output.
    pub source_id: Option<String>,
    pub asr_model: String,
    pub use_gpu: bool,
    pub overlay: OverlaySettings,
    /// User-defined Japanese -> target-language terms (creator names, game terms, etc.).
    pub glossary: Vec<GlossaryEntry>,
    /// Model files the user pointed at (already on disk elsewhere); used only after verification.
    pub model_paths: HashMap<String, String>,
    pub verified: Vec<VerifiedRecord>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target_language: TargetLanguage::En,
            show_japanese: true,
            source_id: None,
            asr_model: DEFAULT_ASR_ID.into(),
            use_gpu: true,
            overlay: OverlaySettings::default(),
            glossary: Vec::new(),
            model_paths: HashMap::new(),
            verified: Vec::new(),
        }
    }
}

pub fn app_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("KikoeLive")
}

fn path() -> PathBuf {
    app_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        let p = path();
        match std::fs::read_to_string(&p) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("settings unreadable ({e}); keeping a copy and using defaults");
                    let _ = std::fs::copy(&p, p.with_extension("json.bad"));
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path();
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_bounds_when_visible_on_monitor() {
        let mon = [LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 }];
        let o = OverlaySettings { x: Some(400.0), y: Some(850.0), width: Some(900.0), height: Some(150.0), ..Default::default() };
        assert!(o.validated_bounds(&mon).is_some());
    }

    #[test]
    fn rejects_offscreen_overlay_after_monitor_disconnect() {
        let mon = [LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 }];
        let o = OverlaySettings { x: Some(2500.0), y: Some(300.0), width: Some(900.0), height: Some(150.0), ..Default::default() };
        assert!(o.validated_bounds(&mon).is_none());
    }

    #[test]
    fn rejects_degenerate_or_nan_bounds() {
        let mon = [LogicalRect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 }];
        let tiny = OverlaySettings { x: Some(100.0), y: Some(100.0), width: Some(120.0), height: Some(150.0), ..Default::default() };
        assert!(tiny.validated_bounds(&mon).is_none());
        let nan = OverlaySettings { x: Some(f64::NAN), y: Some(100.0), width: Some(900.0), height: Some(150.0), ..Default::default() };
        assert!(nan.validated_bounds(&mon).is_none());
    }
}
