//! Lock-free atomic flags shared between the isolated OS hook thread and
//! the input injection / async orchestration layers (Invariant 6).

use crate::InputError;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// All fields are strictly lock-free atomics so the OS hook thread can signal
/// preemption or hard kill in nanoseconds even if the async runtime hangs.
#[derive(Debug)]
pub struct SafetyFlags {
    kill_triggered: AtomicBool,
    paused_by_human: AtomicBool,
    agent_active: AtomicBool,
    awaiting_approval: AtomicBool,
    last_esc_ms: AtomicU64,
    last_human_input_ms: AtomicU64,
    preemption_distance_px: AtomicU32,
    double_esc_window_ms: AtomicU64,
}

impl Default for SafetyFlags {
    fn default() -> Self {
        Self::new(15, 1000)
    }
}

impl SafetyFlags {
    pub fn new(preemption_distance_px: u32, double_esc_window_ms: u64) -> Self {
        Self {
            kill_triggered: AtomicBool::new(false),
            paused_by_human: AtomicBool::new(false),
            agent_active: AtomicBool::new(false),
            awaiting_approval: AtomicBool::new(false),
            last_esc_ms: AtomicU64::new(0),
            last_human_input_ms: AtomicU64::new(0),
            preemption_distance_px: AtomicU32::new(preemption_distance_px.max(5)),
            double_esc_window_ms: AtomicU64::new(double_esc_window_ms.max(250)),
        }
    }

    /// Checked immediately before EVERY OS mouse/keyboard syscall.
    #[inline]
    pub fn check_can_inject(&self) -> Result<(), InputError> {
        if self.kill_triggered.load(Ordering::SeqCst) {
            return Err(InputError::KillSwitchActive);
        }
        if self.paused_by_human.load(Ordering::SeqCst) {
            return Err(InputError::HumanPreempted);
        }
        Ok(())
    }

    #[inline]
    pub fn trigger_kill(&self) {
        self.kill_triggered.store(true, Ordering::SeqCst);
        self.agent_active.store(false, Ordering::SeqCst);
        self.awaiting_approval.store(false, Ordering::SeqCst);
    }

    #[inline]
    pub fn is_killed(&self) -> bool {
        self.kill_triggered.load(Ordering::SeqCst)
    }

    #[inline]
    pub fn pause_for_human(&self, at_ms: u64) {
        self.paused_by_human.store(true, Ordering::SeqCst);
        self.last_human_input_ms.store(at_ms, Ordering::Release);
    }

    #[inline]
    pub fn is_paused_by_human(&self) -> bool {
        self.paused_by_human.load(Ordering::SeqCst)
    }

    #[inline]
    pub fn set_agent_active(&self, active: bool) {
        self.agent_active.store(active, Ordering::SeqCst);
    }

    #[inline]
    pub fn is_agent_active(&self) -> bool {
        self.agent_active.load(Ordering::SeqCst)
    }

    #[inline]
    pub fn set_awaiting_approval(&self, awaiting: bool) {
        self.awaiting_approval.store(awaiting, Ordering::SeqCst);
    }

    #[inline]
    pub fn is_awaiting_approval(&self) -> bool {
        self.awaiting_approval.load(Ordering::SeqCst)
    }

    #[inline]
    pub fn resume_from_human_pause(&self) {
        self.paused_by_human.store(false, Ordering::SeqCst);
    }

    #[inline]
    pub fn reset_all(&self) {
        self.kill_triggered.store(false, Ordering::SeqCst);
        self.paused_by_human.store(false, Ordering::SeqCst);
        self.agent_active.store(false, Ordering::SeqCst);
        self.awaiting_approval.store(false, Ordering::SeqCst);
        self.last_esc_ms.store(0, Ordering::Release);
    }

    #[inline]
    pub fn preemption_distance_px(&self) -> u32 {
        self.preemption_distance_px.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn set_preemption_distance_px(&self, px: u32) {
        self.preemption_distance_px.store(px.max(5), Ordering::Relaxed);
    }

    #[inline]
    pub fn set_double_esc_window_ms(&self, ms: u64) {
        self.double_esc_window_ms.store(ms.max(250), Ordering::Relaxed);
    }

    /// Processes a physical `Esc` press. Returns `true` if it completes an `Esc x 2`
    /// kill-switch chord within `double_esc_window_ms`.
    pub fn record_physical_escape(&self, now_ms: u64) -> bool {
        let prev = self.last_esc_ms.swap(now_ms, Ordering::SeqCst);
        let window = self.double_esc_window_ms.load(Ordering::Relaxed);
        if prev > 0 && now_ms.saturating_sub(prev) <= window {
            self.trigger_kill();
            self.last_esc_ms.store(0, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub fn last_human_input_ms(&self) -> u64 {
        self.last_human_input_ms.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_esc_within_window_triggers_kill() {
        let flags = SafetyFlags::new(15, 1000);
        assert!(!flags.record_physical_escape(1000));
        assert!(!flags.is_killed());
        assert!(flags.record_physical_escape(1600));
        assert!(flags.is_killed());
        assert!(matches!(flags.check_can_inject(), Err(InputError::KillSwitchActive)));
    }

    #[test]
    fn slow_esc_does_not_trigger_kill() {
        let flags = SafetyFlags::new(15, 1000);
        assert!(!flags.record_physical_escape(1000));
        assert!(!flags.record_physical_escape(2500));
        assert!(!flags.is_killed());
    }
}
