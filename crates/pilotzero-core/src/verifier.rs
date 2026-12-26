//! Pure deterministic closed-loop action verification and stuck-loop circuit breaker.

use serde::{Deserialize, Serialize};

/// Snapshot of observable UI state captured immediately before/after a mutating action.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ActionObservation {
    pub dhash: u64,
    pub focused_node_id: Option<u32>,
    pub window_title: String,
}

impl ActionObservation {
    #[inline]
    pub fn hamming_distance(&self, other: &ActionObservation) -> u32 {
        (self.dhash ^ other.dhash).count_ones()
    }

    #[inline]
    pub fn has_changed_from(&self, before: &ActionObservation) -> bool {
        self.hamming_distance(before) > 0
            || self.focused_node_id != before.focused_node_id
            || self.window_title != before.window_title
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum VerificationOutcome {
    /// Action produced measurable visual or UIA focus/window change.
    Progressed {
        dhash_distance: u32,
        focus_changed: bool,
    },
    /// First consecutive no-op (within normal retry tolerance).
    NoOp { consecutive_no_ops: u32 },
    /// 2+ consecutive no-ops: trigger `capture_roi_highres()` + structured `no_op_feedback`.
    StuckNoOp {
        consecutive_no_ops: u32,
        roi_center: Option<(u16, u16)>,
        feedback: String,
    },
    /// Max consecutive no-op circuit breaker tripped (default 4) -> pause for human.
    CircuitBreakerTripped {
        consecutive_no_ops: u32,
        reason: String,
    },
}

/// Deterministic state tracker for closed-loop post-action verification.
#[derive(Debug, Clone)]
pub struct ActionVerifier {
    stuck_threshold: u32,
    max_consecutive_no_ops: u32,
    consecutive_no_ops: u32,
    stuck_recoveries: u64,
    last_target: Option<(u16, u16)>,
}

impl Default for ActionVerifier {
    fn default() -> Self {
        Self::new(2, 4)
    }
}

impl ActionVerifier {
    pub fn new(stuck_threshold: u32, max_consecutive_no_ops: u32) -> Self {
        Self {
            stuck_threshold: stuck_threshold.max(1),
            max_consecutive_no_ops: max_consecutive_no_ops.max(stuck_threshold.max(1) + 1),
            consecutive_no_ops: 0,
            stuck_recoveries: 0,
            last_target: None,
        }
    }

    pub fn consecutive_no_ops(&self) -> u32 {
        self.consecutive_no_ops
    }

    pub fn stuck_recoveries(&self) -> u64 {
        self.stuck_recoveries
    }

    pub fn reset(&mut self) {
        self.consecutive_no_ops = 0;
        self.last_target = None;
    }

    pub fn record_target(&mut self, point: Option<(u16, u16)>) {
        self.last_target = point;
    }

    /// Evaluates pre- vs post-action observation and emits the next recovery directive.
    pub fn evaluate(
        &mut self,
        before: &ActionObservation,
        after: &ActionObservation,
    ) -> VerificationOutcome {
        let dist = before.hamming_distance(after);
        let focus_changed =
            before.focused_node_id != after.focused_node_id || before.window_title != after.window_title;

        if dist > 0 || focus_changed {
            self.consecutive_no_ops = 0;
            return VerificationOutcome::Progressed {
                dhash_distance: dist,
                focus_changed,
            };
        }

        self.consecutive_no_ops = self.consecutive_no_ops.saturating_add(1);
        let count = self.consecutive_no_ops;

        if count >= self.max_consecutive_no_ops {
            return VerificationOutcome::CircuitBreakerTripped {
                consecutive_no_ops: count,
                reason: format!(
                    "Paused after {count} consecutive actions with no visual or focus change"
                ),
            };
        }

        if count >= self.stuck_threshold {
            self.stuck_recoveries = self.stuck_recoveries.saturating_add(1);
            let roi_center = self.last_target;
            let feedback = match roi_center {
                Some((x, y)) => format!(
                    "no_op_feedback: {count} consecutive actions near ({x}, {y}) produced zero dHash delta and zero UIA focus change. Inspect the zoomed high-res ROI crop carefully and adjust coordinates or strategy."
                ),
                None => format!(
                    "no_op_feedback: {count} consecutive actions produced zero dHash delta and zero UIA focus change. Re-verify target visibility and focus before retrying."
                ),
            };
            return VerificationOutcome::StuckNoOp {
                consecutive_no_ops: count,
                roi_center,
                feedback,
            };
        }

        VerificationOutcome::NoOp {
            consecutive_no_ops: count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_stuck_no_op_and_trips_circuit_breaker_at_4() {
        let mut verifier = ActionVerifier::default();
        verifier.record_target(Some((512, 340)));
        let obs = ActionObservation {
            dhash: 0xDEAD_BEEF_CAFE_BABE,
            focused_node_id: Some(7),
            window_title: "Editor".into(),
        };

        assert!(matches!(
            verifier.evaluate(&obs, &obs),
            VerificationOutcome::NoOp {
                consecutive_no_ops: 1
            }
        ));

        match verifier.evaluate(&obs, &obs) {
            VerificationOutcome::StuckNoOp {
                consecutive_no_ops,
                roi_center,
                feedback,
            } => {
                assert_eq!(consecutive_no_ops, 2);
                assert_eq!(roi_center, Some((512, 340)));
                assert!(feedback.contains("no_op_feedback"));
            }
            other => panic!("expected StuckNoOp, got {other:?}"),
        }
        assert_eq!(verifier.stuck_recoveries(), 1);

        assert!(matches!(
            verifier.evaluate(&obs, &obs),
            VerificationOutcome::StuckNoOp {
                consecutive_no_ops: 3,
                ..
            }
        ));

        assert!(matches!(
            verifier.evaluate(&obs, &obs),
            VerificationOutcome::CircuitBreakerTripped {
                consecutive_no_ops: 4,
                ..
            }
        ));

        // Progress resets consecutive counter cleanly.
        let changed = ActionObservation {
            dhash: 0xDEAD_BEEF_CAFE_0001,
            focused_node_id: Some(8),
            window_title: "Editor".into(),
        };
        assert!(matches!(
            verifier.evaluate(&obs, &changed),
            VerificationOutcome::Progressed { .. }
        ));
        assert_eq!(verifier.consecutive_no_ops(), 0);
    }
}
