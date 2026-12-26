//! Deterministic finite state machine governing Pilot Zero's execution lifecycle.

use crate::coords::NormalizedRect;
use crate::protocol::SafetyTier;
use crate::types::{ActionCommand, AgentMode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TransitionError {
    #[error("illegal state transition from {from} on event {event}")]
    Illegal { from: String, event: String },
    #[error("approval id mismatch: expected {expected}, got {actual}")]
    ApprovalMismatch { expected: String, actual: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentState {
    Idle,
    Listening,
    Thinking {
        instruction: String,
    },
    Acting {
        step: u32,
        summary: String,
    },
    Guiding {
        summary: String,
    },
    AwaitingApproval {
        approval_id: String,
        tier: SafetyTier,
        category: String,
        reason: String,
        action_summary: String,
        target_rect: Option<NormalizedRect>,
        expires_at_ms: u64,
    },
    PausedByHuman {
        reason: String,
        paused_at_ms: u64,
    },
    Killed {
        at_ms: u64,
    },
    Error {
        code: String,
        message: String,
    },
}

impl AgentState {
    pub fn name(&self) -> &'static str {
        match self {
            AgentState::Idle => "idle",
            AgentState::Listening => "listening",
            AgentState::Thinking { .. } => "thinking",
            AgentState::Acting { .. } => "acting",
            AgentState::Guiding { .. } => "guiding",
            AgentState::AwaitingApproval { .. } => "awaiting_approval",
            AgentState::PausedByHuman { .. } => "paused_by_human",
            AgentState::Killed { .. } => "killed",
            AgentState::Error { .. } => "error",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self,
            AgentState::Listening
                | AgentState::Thinking { .. }
                | AgentState::Acting { .. }
                | AgentState::Guiding { .. }
                | AgentState::AwaitingApproval { .. }
        )
    }

    pub fn allows_input_injection(&self) -> bool {
        matches!(self, AgentState::Acting { .. })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransitionEvent {
    StartListening,
    SubmitInstruction {
        instruction: String,
        mode: AgentMode,
    },
    BeginAction {
        step: u32,
        summary: String,
        command: ActionCommand,
    },
    BeginGuide {
        summary: String,
    },
    RequestApproval {
        approval_id: String,
        tier: SafetyTier,
        category: String,
        reason: String,
        action_summary: String,
        target_rect: Option<NormalizedRect>,
        expires_at_ms: u64,
    },
    Approve {
        approval_id: String,
        step: u32,
        summary: String,
    },
    RejectApproval,
    HumanPreempt {
        reason: String,
        at_ms: u64,
    },
    Resume,
    Complete,
    Kill {
        at_ms: u64,
    },
    Reset,
    Fail {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct SessionStateMachine {
    state: AgentState,
    mode: AgentMode,
}

impl Default for SessionStateMachine {
    fn default() -> Self {
        Self::new(AgentMode::Act)
    }
}

impl SessionStateMachine {
    pub fn new(mode: AgentMode) -> Self {
        Self {
            state: AgentState::Idle,
            mode,
        }
    }

    pub fn state(&self) -> &AgentState {
        &self.state
    }

    pub fn mode(&self) -> AgentMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: AgentMode) {
        self.mode = mode;
    }

    pub fn apply(&mut self, event: TransitionEvent) -> Result<&AgentState, TransitionError> {
        // Hard kill switch unconditionally overrides EVERY state.
        if let TransitionEvent::Kill { at_ms } = event {
            self.state = AgentState::Killed { at_ms };
            return Ok(&self.state);
        }

        // Human preemption immediately pauses any active execution.
        if let TransitionEvent::HumanPreempt { ref reason, at_ms } = event {
            if matches!(
                self.state,
                AgentState::Thinking { .. }
                    | AgentState::Acting { .. }
                    | AgentState::AwaitingApproval { .. }
            ) {
                self.state = AgentState::PausedByHuman {
                    reason: reason.clone(),
                    paused_at_ms: at_ms,
                };
            }
            return Ok(&self.state);
        }

        // Fail is always legal from non-killed states.
        if let TransitionEvent::Fail { code, message } = event {
            if matches!(self.state, AgentState::Killed { .. }) {
                return Err(TransitionError::Illegal {
                    from: "killed".into(),
                    event: "fail".into(),
                });
            }
            self.state = AgentState::Error { code, message };
            return Ok(&self.state);
        }

        let next = match (&self.state, event) {
            (_, TransitionEvent::Reset) => AgentState::Idle,

            (
                AgentState::Idle | AgentState::PausedByHuman { .. } | AgentState::Error { .. },
                TransitionEvent::StartListening,
            ) => AgentState::Listening,

            (
                AgentState::Idle
                | AgentState::Listening
                | AgentState::Acting { .. }
                | AgentState::Guiding { .. }
                | AgentState::PausedByHuman { .. }
                | AgentState::Error { .. },
                TransitionEvent::SubmitInstruction { instruction, mode },
            ) => {
                self.mode = mode;
                AgentState::Thinking { instruction }
            }

            (
                AgentState::Thinking { .. } | AgentState::Acting { .. },
                TransitionEvent::BeginAction { step, summary, .. },
            ) => AgentState::Acting { step, summary },

            (
                AgentState::Thinking { .. } | AgentState::Guiding { .. },
                TransitionEvent::BeginGuide { summary },
            ) => AgentState::Guiding { summary },

            (
                AgentState::Thinking { .. } | AgentState::Acting { .. },
                TransitionEvent::RequestApproval {
                    approval_id,
                    tier,
                    category,
                    reason,
                    action_summary,
                    target_rect,
                    expires_at_ms,
                },
            ) => AgentState::AwaitingApproval {
                approval_id,
                tier,
                category,
                reason,
                action_summary,
                target_rect,
                expires_at_ms,
            },

            (
                AgentState::AwaitingApproval { approval_id: expected, .. },
                TransitionEvent::Approve {
                    approval_id: actual,
                    step,
                    summary,
                },
            ) => {
                if expected != &actual {
                    return Err(TransitionError::ApprovalMismatch {
                        expected: expected.clone(),
                        actual,
                    });
                }
                AgentState::Acting { step, summary }
            }

            (AgentState::AwaitingApproval { .. }, TransitionEvent::RejectApproval) => {
                AgentState::Idle
            }

            (AgentState::PausedByHuman { .. }, TransitionEvent::Resume) => AgentState::Idle,

            (
                AgentState::Listening
                | AgentState::Thinking { .. }
                | AgentState::Acting { .. }
                | AgentState::Guiding { .. }
                | AgentState::PausedByHuman { .. },
                TransitionEvent::Complete,
            ) => AgentState::Idle,

            (from, ev) => {
                return Err(TransitionError::Illegal {
                    from: from.name().into(),
                    event: format!("{ev:?}").split('(').next().unwrap_or("event").into(),
                });
            }
        };

        self.state = next;
        Ok(&self.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coords::NormalizedPoint;

    #[test]
    fn kill_cannot_jump_to_acting_without_reset() {
        let mut sm = SessionStateMachine::default();
        sm.apply(TransitionEvent::Kill { at_ms: 42 }).unwrap();
        let err = sm
            .apply(TransitionEvent::BeginAction {
                step: 1,
                summary: "click".into(),
                command: ActionCommand::Click {
                    point: NormalizedPoint::new(100, 100).unwrap(),
                    button: crate::types::MouseButton::Left,
                    label: None,
                },
            })
            .unwrap_err();
        assert!(matches!(err, TransitionError::Illegal { .. }));
        sm.apply(TransitionEvent::Reset).unwrap();
        assert_eq!(sm.state(), &AgentState::Idle);
    }
}
