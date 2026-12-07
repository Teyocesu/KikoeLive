//! Deterministic session lifecycle state machine for the desktop backend.
//!
//! Serializes `start` / `stop` / loading-cancel transitions via a monotonic
//! `session_id` and active-thread flags (`starting`, `stop_pending`), so a
//! cancelled start thread can never publish `Loading`/`Running` after `stop()`
//! and overlapping loads cannot race for GPU VRAM.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Loading,
    WaitingPermission,
    Running,
    Stopping,
    Error,
}

pub type PhaseNotice = (Phase, Option<String>);

pub struct SessionMachine {
    phase: Phase,
    detail: Option<String>,
    session_id: u64,
    starting: bool,
    stop_pending: bool,
    start_cancel: Option<Arc<AtomicBool>>,
}

impl Default for SessionMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionMachine {
    pub fn new() -> Self {
        Self {
            phase: Phase::Idle,
            detail: None,
            session_id: 0,
            starting: false,
            stop_pending: false,
            start_cancel: None,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    pub fn is_active_or_loading(&self, has_pipeline: bool) -> bool {
        has_pipeline || matches!(self.phase, Phase::Loading | Phase::Running)
    }

    /// Reserve a new loading session. Rejects overlapping starts while a
    /// pipeline is running, loading, or tearing down.
    pub fn begin_start(&mut self, has_pipeline: bool) -> Result<(u64, Arc<AtomicBool>, PhaseNotice), &'static str> {
        if self.starting || self.stop_pending || has_pipeline || matches!(self.phase, Phase::Loading | Phase::Stopping) {
            return Err("already running");
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.session_id += 1;
        self.starting = true;
        self.phase = Phase::Loading;
        self.detail = None;
        self.start_cancel = Some(cancel.clone());
        Ok((self.session_id, cancel, (Phase::Loading, None)))
    }

    /// Roll back state cleanly if spawning `kikoe-start` itself fails.
    pub fn rollback_spawn_failed(&mut self, sid: u64, cancel: &Arc<AtomicBool>) -> Option<PhaseNotice> {
        self.starting = false;
        if self.start_cancel.as_ref().is_some_and(|c| Arc::ptr_eq(c, cancel)) {
            self.start_cancel = None;
        }
        if self.session_id == sid {
            self.phase = Phase::Idle;
            self.detail = None;
            return Some((Phase::Idle, None));
        }
        None
    }

    /// Update phase/detail only if `sid` is still the active session.
    pub fn set_phase_for_session(&mut self, sid: u64, phase: Phase, detail: Option<String>) -> Option<PhaseNotice> {
        if self.session_id != sid {
            return None;
        }
        self.phase = phase;
        self.detail = detail.clone();
        Some((phase, detail))
    }

    /// Commit transition to `Running` atomically with pipeline registration.
    /// Returns `None` if this start attempt was cancelled or superseded.
    pub fn commit_running(&mut self, sid: u64, cancel: &AtomicBool, detail: Option<String>) -> Option<PhaseNotice> {
        if cancel.load(Ordering::Acquire) || self.session_id != sid {
            return None;
        }
        self.phase = Phase::Running;
        self.detail = detail.clone();
        Some((Phase::Running, detail))
    }

    /// Called when the `kikoe-start` worker exits. If a stop was waiting for
    /// this cancelled load to unwind (and no pipeline stop thread is still
    /// draining), completes the transition to `Idle`.
    pub fn finish_start_thread(&mut self, cancel: &Arc<AtomicBool>, has_pipeline: bool) -> Option<PhaseNotice> {
        self.starting = false;
        if self.start_cancel.as_ref().is_some_and(|c| Arc::ptr_eq(c, cancel)) {
            self.start_cancel = None;
        }
        if self.phase == Phase::Stopping && !self.stop_pending && !has_pipeline {
            self.phase = Phase::Idle;
            self.detail = None;
            return Some((Phase::Idle, None));
        }
        None
    }

    /// Begin stopping the active pipeline and/or cancelling an in-flight load.
    /// Returns `None` when a stop is already in progress so a repeated `Stop`
    /// cannot bump `session_id` and prevent the active teardown from reaching `Idle`.
    pub fn begin_stop(&mut self, took_pipeline: bool) -> Option<(u64, PhaseNotice)> {
        if self.phase == Phase::Stopping || (self.stop_pending && !took_pipeline) {
            return None;
        }
        self.session_id += 1;
        let sid = self.session_id;
        if let Some(c) = self.start_cancel.take() {
            c.store(true, Ordering::Release);
        }
        if took_pipeline {
            self.stop_pending = true;
        }
        let next = if took_pipeline || self.starting || self.stop_pending {
            Phase::Stopping
        } else {
            Phase::Idle
        };
        self.phase = next;
        self.detail = None;
        Some((sid, (next, None)))
    }

    /// Called when the background `handle.stop()` thread finishes.
    pub fn finish_stop_thread(&mut self, stop_sid: u64, has_pipeline: bool, detail: Option<String>) -> Option<PhaseNotice> {
        self.stop_pending = false;
        if self.session_id == stop_sid && !self.starting && !has_pipeline {
            self.phase = Phase::Idle;
            self.detail = detail.clone();
            return Some((Phase::Idle, detail));
        }
        None
    }

    /// Cancel any in-flight start on application exit.
    pub fn begin_stop_blocking(&mut self) {
        self.session_id += 1;
        if let Some(c) = self.start_cancel.take() {
            c.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_start_loading_running_stop_idle() {
        let mut m = SessionMachine::new();
        let (sid, cancel, ev) = m.begin_start(false).unwrap();
        assert_eq!(ev, (Phase::Loading, None));
        assert!(m.is_active_or_loading(false));

        assert_eq!(
            m.set_phase_for_session(sid, Phase::Loading, Some("Loading speech recognition…".into())),
            Some((Phase::Loading, Some("Loading speech recognition…".into())))
        );
        assert_eq!(
            m.commit_running(sid, &cancel, Some("Listening to Speakers".into())),
            Some((Phase::Running, Some("Listening to Speakers".into())))
        );
        assert_eq!(m.finish_start_thread(&cancel, true), None);
        assert_eq!(m.phase(), Phase::Running);

        let (stop_sid, ev) = m.begin_stop(true).unwrap();
        assert_eq!(ev, (Phase::Stopping, None));
        assert!(m.begin_start(false).is_err(), "cannot restart while stopping");

        assert_eq!(
            m.finish_stop_thread(stop_sid, false, Some("Stopped in 180 ms".into())),
            Some((Phase::Idle, Some("Stopped in 180 ms".into())))
        );
        assert_eq!(m.phase(), Phase::Idle);
    }

    #[test]
    fn stop_during_loading_holds_stopping_until_start_unwinds_and_blocks_double_start() {
        let mut m = SessionMachine::new();
        let (sid, cancel, _) = m.begin_start(false).unwrap();

        // User clicks Stop while Whisper is still loading.
        let (_stop_sid, ev) = m.begin_stop(false).unwrap();
        assert_eq!(ev, (Phase::Stopping, None));
        assert!(cancel.load(Ordering::Acquire));

        // Overlapping start attempt must be rejected until the cancelled loader exits.
        assert!(m.begin_start(false).is_err());

        // Stale loading progress or commit_running from the cancelled thread is ignored.
        assert_eq!(m.set_phase_for_session(sid, Phase::Loading, Some("Opening audio…".into())), None);
        assert_eq!(m.commit_running(sid, &cancel, Some("Listening".into())), None);

        // Once the cancelled start thread finishes unwinding, phase transitions cleanly to Idle.
        assert_eq!(m.finish_start_thread(&cancel, false), Some((Phase::Idle, None)));
        assert_eq!(m.phase(), Phase::Idle);

        // Now a fresh start succeeds.
        assert!(m.begin_start(false).is_ok());
    }

    #[test]
    fn stop_immediately_after_commit_waits_for_both_start_and_stop_threads() {
        // Ordering A: start thread exits before stop thread finishes.
        let mut m = SessionMachine::new();
        let (sid, cancel, _) = m.begin_start(false).unwrap();
        assert!(m.commit_running(sid, &cancel, Some("Listening".into())).is_some());

        let (stop_sid, ev) = m.begin_stop(true).unwrap();
        assert_eq!(ev, (Phase::Stopping, None));
        assert_eq!(m.finish_start_thread(&cancel, false), None, "stop thread still draining");
        assert_eq!(m.phase(), Phase::Stopping);
        assert_eq!(
            m.finish_stop_thread(stop_sid, false, Some("Stopped".into())),
            Some((Phase::Idle, Some("Stopped".into())))
        );

        // Ordering B: stop thread finishes before start thread reaches its exit block.
        let mut m2 = SessionMachine::new();
        let (sid2, cancel2, _) = m2.begin_start(false).unwrap();
        assert!(m2.commit_running(sid2, &cancel2, Some("Listening".into())).is_some());

        let (stop_sid2, _) = m2.begin_stop(true).unwrap();
        assert_eq!(m2.finish_stop_thread(stop_sid2, false, Some("Stopped".into())), None, "start thread not exited yet");
        assert_eq!(m2.phase(), Phase::Stopping);
        assert_eq!(m2.finish_start_thread(&cancel2, false), Some((Phase::Idle, None)));
        assert_eq!(m2.phase(), Phase::Idle);
    }

    #[test]
    fn spawn_failure_rolls_back_to_idle_and_allows_retry() {
        let mut m = SessionMachine::new();
        let (sid, cancel, _) = m.begin_start(false).unwrap();
        assert_eq!(m.rollback_spawn_failed(sid, &cancel), Some((Phase::Idle, None)));
        assert_eq!(m.phase(), Phase::Idle);
        assert!(m.begin_start(false).is_ok());
    }

    #[test]
    fn start_error_updates_phase_only_when_not_superseded() {
        let mut m = SessionMachine::new();
        let (sid, cancel, _) = m.begin_start(false).unwrap();
        assert_eq!(m.finish_start_thread(&cancel, false), None);
        assert_eq!(
            m.set_phase_for_session(sid, Phase::Error, Some("missing model".into())),
            Some((Phase::Error, Some("missing model".into())))
        );
        assert_eq!(m.phase(), Phase::Error);
        assert_eq!(m.detail(), Some("missing model"));

        // Retry from Error state succeeds; old session id can never overwrite it.
        let (sid2, _cancel2, _) = m.begin_start(false).unwrap();
        assert_ne!(sid, sid2);
        assert_eq!(m.set_phase_for_session(sid, Phase::Error, Some("late error".into())), None);
        assert_eq!(m.phase(), Phase::Loading);
    }

    #[test]
    fn stop_while_idle_is_idempotent() {
        let mut m = SessionMachine::new();
        let (_sid, ev) = m.begin_stop(false).unwrap();
        assert_eq!(ev, (Phase::Idle, None));
        assert_eq!(m.phase(), Phase::Idle);
    }

    #[test]
    fn repeated_stop_during_stopping_does_not_wedge_app() {
        // Case A: double Stop while stopping an active pipeline.
        let mut m = SessionMachine::new();
        let (sid, cancel, _) = m.begin_start(false).unwrap();
        assert!(m.commit_running(sid, &cancel, Some("Listening".into())).is_some());
        assert_eq!(m.finish_start_thread(&cancel, true), None);

        let (stop_sid, ev) = m.begin_stop(true).unwrap();
        assert_eq!(ev, (Phase::Stopping, None));
        // Second Stop arrives while first stop thread is still draining: must be a no-op.
        assert_eq!(m.begin_stop(false), None);
        assert_eq!(m.phase(), Phase::Stopping);

        // First stop thread completes and MUST still match stop_sid and return to Idle.
        assert_eq!(
            m.finish_stop_thread(stop_sid, false, Some("Stopped in 90 ms".into())),
            Some((Phase::Idle, Some("Stopped in 90 ms".into())))
        );
        assert_eq!(m.phase(), Phase::Idle);
        assert!(m.begin_start(false).is_ok(), "Start must be unlocked again");

        // Case B: double Stop while cancelling an in-flight load.
        let mut m2 = SessionMachine::new();
        let (_sid2, cancel2, _) = m2.begin_start(false).unwrap();
        assert!(m2.begin_stop(false).is_some());
        assert_eq!(m2.begin_stop(false), None);
        assert_eq!(m2.finish_start_thread(&cancel2, false), Some((Phase::Idle, None)));
        assert!(m2.begin_start(false).is_ok());
    }
}
