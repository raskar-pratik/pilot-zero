//! Tier-1 deterministic safety policy engine, sensitive field/action classifier,
//! and single-use HMAC-signed approval token manager for Pilot Zero's 2-tier safety gate.

use hmac::{Hmac, Mac};
use once_cell::sync::Lazy;
use pilotzero_core::{A11yNode, ActionCommand, NormalizedRect, SafetyTier};
use rand::RngCore;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

static DESTRUCTIVE_CMD_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(sudo|rm\s+-[a-z]*[rf]|rm\s+|rmdir\s+/s|del\s+/[fqsa]|erase\s+/[fqsa]|format\s+[a-z]:|diskpart|mkfs|dd\s+if=|chmod\s+777|remove-item\b.*-(recurse|force)|remove-itemproperty\b|set-itemproperty\b.*hk(lm|cu):|reg\s+(delete|add)\b|bcdedit\b|drop\s+table|drop\s+database|truncate\s+table|curl\b.*\|\s*(sh|bash)|wget\b.*\|\s*(sh|bash)|invoke-expression|\biex\b|shutdown\b|reboot\b|stop-computer\b|restart-computer\b)",
    )
    .expect("valid destructive command regex")
});

static PAYMENT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(pay\s+now|checkout|check\s+out|place\s+order|complete\s+purchase|confirm\s+purchase|confirm\s+order|buy\s+now|purchase|wire\s+transfer|transfer\s+funds|send\s+money|authorize\s+payment|confirm\s+payment|subscribe\s+now)\b",
    )
    .expect("valid payment regex")
});

static IRREVERSIBLE_SEND_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(send\s+email|send\s+message|send\s+now|^send$|reply\s+all|publish|post\s+publicly|delete\s+permanently|permanently\s+delete|empty\s+trash|delete\s+account|close\s+account|uninstall|^delete$|^erase$)\b",
    )
    .expect("valid send/delete regex")
});

static SENSITIVE_FIELD_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(password|passwd|passphrase|pin\s*code|cvv|cvc|card\s+number|credit\s+card|ssn|social\s+security|api[\s_-]*key|secret[\s_-]*key|access[\s_-]*token|private[\s_-]*key|seed\s+phrase|recovery\s+phrase|otp|2fa|verification\s+code)\b",
    )
    .expect("valid sensitive field regex")
});

static TERMINAL_PROC_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(powershell|pwsh|cmd\.exe|windowsterminal|wt\.exe|terminal|iterm|alacritty|kitty|wezterm|bash|zsh|fish|konsole|gnome-terminal)",
    )
    .expect("valid terminal process regex")
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskCategory {
    None,
    PasswordOrSecret,
    DestructiveCommand,
    PaymentOrCheckout,
    IrreversibleSendOrDelete,
}

impl RiskCategory {
    pub fn label(&self) -> &'static str {
        match self {
            RiskCategory::None => "low_risk",
            RiskCategory::PasswordOrSecret => "password_or_secret",
            RiskCategory::DestructiveCommand => "destructive_command",
            RiskCategory::PaymentOrCheckout => "payment_or_checkout",
            RiskCategory::IrreversibleSendOrDelete => "irreversible_send_or_delete",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SafetyVerdict {
    Allow,
    RequireApproval {
        tier: SafetyTier,
        category: RiskCategory,
        risk_score: u8,
        reason: String,
        target_rect: Option<NormalizedRect>,
        target_label: String,
    },
    Deny {
        reason: String,
    },
}

/// Contextual facts used by the deterministic policy engine.
#[derive(Debug, Clone, Default)]
pub struct ActionContext<'a> {
    pub window_title: &'a str,
    pub process_name: &'a str,
    pub target_node: Option<&'a A11yNode>,
    pub focused_node: Option<&'a A11yNode>,
}

#[derive(Debug, Clone)]
pub struct SafetyConfig {
    pub enabled: bool,
    pub approval_ttl_ms: u64,
    pub gate_password_fields: bool,
    pub gate_payments: bool,
    pub gate_destructive_commands: bool,
    pub gate_irreversible_ui: bool,
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            approval_ttl_ms: 60_000,
            gate_password_fields: true,
            gate_payments: true,
            gate_destructive_commands: true,
            gate_irreversible_ui: true,
        }
    }
}

/// Deterministic Tier-1 safety policy evaluator.
#[derive(Debug, Clone)]
pub struct SafetyEngine {
    config: SafetyConfig,
}

impl Default for SafetyEngine {
    fn default() -> Self {
        Self::new(SafetyConfig::default())
    }
}

impl SafetyEngine {
    pub fn new(config: SafetyConfig) -> Self {
        Self { config }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.config.enabled = enabled;
    }

    pub fn approval_ttl_ms(&self) -> u64 {
        self.config.approval_ttl_ms
    }

    /// Evaluates an `ActionCommand` against deterministic safety rules.
    pub fn evaluate(&self, command: &ActionCommand, ctx: &ActionContext<'_>) -> SafetyVerdict {
        if !self.config.enabled {
            return SafetyVerdict::Allow;
        }

        // Non-mutating guide overlays never require human approval.
        if matches!(
            command,
            ActionCommand::Highlight { .. }
                | ActionCommand::DrawCircle { .. }
                | ActionCommand::DrawArrow { .. }
                | ActionCommand::Callout { .. }
                | ActionCommand::ClearOverlay
                | ActionCommand::Wait { .. }
                | ActionCommand::AskUser { .. }
                | ActionCommand::Complete { .. }
                | ActionCommand::Move { .. }
        ) {
            return SafetyVerdict::Allow;
        }

        let target_rect = ctx.target_node.map(|n| n.bounds);
        let in_terminal = TERMINAL_PROC_RE.is_match(ctx.process_name)
            || TERMINAL_PROC_RE.is_match(ctx.window_title);

        match command {
            ActionCommand::TypeText { text, .. } => {
                // Typing into a password/secret field always gates.
                if self.config.gate_password_fields {
                    if let Some(node) = ctx.focused_node.or(ctx.target_node) {
                        if node.is_password
                            || SENSITIVE_FIELD_RE.is_match(&node.name)
                            || SENSITIVE_FIELD_RE.is_match(&node.automation_id)
                        {
                            return SafetyVerdict::RequireApproval {
                                tier: SafetyTier::High,
                                category: RiskCategory::PasswordOrSecret,
                                risk_score: 95,
                                reason: format!(
                                    "Typing into sensitive/password field \"{}\"",
                                    node.name
                                ),
                                target_rect: Some(node.bounds),
                                target_label: node.name.clone(),
                            };
                        }
                    }
                }

                // Destructive command detection (always checked in terminals, or obvious shell commands).
                if self.config.gate_destructive_commands
                    && DESTRUCTIVE_CMD_RE.is_match(text)
                    && (in_terminal
                        || text.contains("rm -")
                        || text.contains("sudo ")
                        || text.contains("format ")
                        || text.to_ascii_lowercase().contains("reg delete")
                        || text.to_ascii_lowercase().contains("reg add")
                        || text.to_ascii_lowercase().contains("remove-item"))
                {
                    return SafetyVerdict::RequireApproval {
                        tier: SafetyTier::High,
                        category: RiskCategory::DestructiveCommand,
                        risk_score: 98,
                        reason: format!(
                            "Potentially destructive command detected: \"{}\"",
                            preview(text, 64)
                        ),
                        target_rect,
                        target_label: "Terminal Command".into(),
                    };
                }

                SafetyVerdict::Allow
            }
            ActionCommand::SetValueA11y { name, value, .. } => {
                if self.config.gate_password_fields {
                    let is_pw = ctx.target_node.map(|n| n.is_password).unwrap_or(false)
                        || SENSITIVE_FIELD_RE.is_match(name);
                    if is_pw {
                        return SafetyVerdict::RequireApproval {
                            tier: SafetyTier::High,
                            category: RiskCategory::PasswordOrSecret,
                            risk_score: 95,
                            reason: format!("Setting value on sensitive field \"{name}\""),
                            target_rect,
                            target_label: name.clone(),
                        };
                    }
                }
                if self.config.gate_destructive_commands && DESTRUCTIVE_CMD_RE.is_match(value) {
                    return SafetyVerdict::RequireApproval {
                        tier: SafetyTier::High,
                        category: RiskCategory::DestructiveCommand,
                        risk_score: 92,
                        reason: format!("Destructive command payload detected for \"{name}\""),
                        target_rect,
                        target_label: name.clone(),
                    };
                }
                SafetyVerdict::Allow
            }
            ActionCommand::Click { label, .. }
            | ActionCommand::DoubleClick { label, .. }
            | ActionCommand::RightClick { label, .. } => {
                let text = label
                    .as_deref()
                    .or_else(|| ctx.target_node.map(|n| n.name.as_str()))
                    .unwrap_or("");
                self.classify_ui_trigger(text, target_rect, ctx.target_node)
            }
            ActionCommand::InvokeA11y { name, .. } => {
                self.classify_ui_trigger(name, target_rect, ctx.target_node)
            }
            ActionCommand::PressHotkey { modifiers, key } => {
                let k = key.to_ascii_lowercase();
                let has_ctrl = modifiers.iter().any(|m| matches!(m, pilotzero_core::HotkeyModifier::Ctrl | pilotzero_core::HotkeyModifier::Meta));
                let has_shift = modifiers.iter().any(|m| matches!(m, pilotzero_core::HotkeyModifier::Shift));
                // Ctrl+Enter commonly sends emails/messages immediately.
                if self.config.gate_irreversible_ui && has_ctrl && k == "enter" {
                    return SafetyVerdict::RequireApproval {
                        tier: SafetyTier::High,
                        category: RiskCategory::IrreversibleSendOrDelete,
                        risk_score: 82,
                        reason: "Shortcut Ctrl+Enter may immediately send or submit content".into(),
                        target_rect,
                        target_label: "Ctrl+Enter".into(),
                    };
                }
                // Shift+Delete permanently deletes files bypassing Recycle Bin/Trash.
                if self.config.gate_destructive_commands && has_shift && (k == "delete" || k == "backspace") {
                    return SafetyVerdict::RequireApproval {
                        tier: SafetyTier::High,
                        category: RiskCategory::DestructiveCommand,
                        risk_score: 96,
                        reason: "Shift+Delete permanently deletes items without trash".into(),
                        target_rect,
                        target_label: "Shift+Delete".into(),
                    };
                }
                SafetyVerdict::Allow
            }
            _ => SafetyVerdict::Allow,
        }
    }

    fn classify_ui_trigger(
        &self,
        raw_label: &str,
        target_rect: Option<NormalizedRect>,
        target_node: Option<&A11yNode>,
    ) -> SafetyVerdict {
        let trimmed = raw_label.trim();
        if self.config.gate_password_fields
            && (target_node.map(|n| n.is_password).unwrap_or(false)
                || SENSITIVE_FIELD_RE.is_match(trimmed))
        {
            return SafetyVerdict::RequireApproval {
                tier: SafetyTier::High,
                category: RiskCategory::PasswordOrSecret,
                risk_score: 90,
                reason: format!("Interacting with password/credential element \"{trimmed}\""),
                target_rect,
                target_label: trimmed.to_string(),
            };
        }
        if self.config.gate_payments && PAYMENT_RE.is_match(trimmed) {
            return SafetyVerdict::RequireApproval {
                tier: SafetyTier::High,
                category: RiskCategory::PaymentOrCheckout,
                risk_score: 99,
                reason: format!("Financial/checkout action detected: \"{trimmed}\""),
                target_rect,
                target_label: trimmed.to_string(),
            };
        }
        if self.config.gate_irreversible_ui && IRREVERSIBLE_SEND_RE.is_match(trimmed) {
            return SafetyVerdict::RequireApproval {
                tier: SafetyTier::High,
                category: RiskCategory::IrreversibleSendOrDelete,
                risk_score: 88,
                reason: format!("Irreversible send/delete action detected: \"{trimmed}\""),
                target_rect,
                target_label: trimmed.to_string(),
            };
        }
        SafetyVerdict::Allow
    }
}

fn preview(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ApprovalError {
    #[error("unknown or already-consumed approval id: {0}")]
    NotFound(String),
    #[error("approval token expired")]
    Expired,
    #[error("approval signature invalid")]
    InvalidSignature,
    #[error("approval does not match pending action digest")]
    ActionMismatch,
}

#[derive(Debug, Clone)]
pub struct PendingApproval {
    pub approval_id: String,
    pub action: ActionCommand,
    pub action_digest: [u8; 32],
    pub mac_tag: Vec<u8>,
    pub expires_at_ms: u64,
}

/// Manages single-use, HMAC-authenticated human approval tickets with TTL expiry.
#[derive(Debug)]
pub struct ApprovalManager {
    secret: [u8; 32],
    pending: HashMap<String, PendingApproval>,
}

impl Default for ApprovalManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ApprovalManager {
    pub fn new() -> Self {
        let mut secret = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut secret);
        Self {
            secret,
            pending: HashMap::new(),
        }
    }

    pub fn issue(&mut self, action: ActionCommand, ttl_ms: u64) -> PendingApproval {
        let now = now_unix_ms();
        let expires_at_ms = now.saturating_add(ttl_ms);
        let approval_id = Uuid::new_v4().to_string();
        let action_digest = hash_action(&action);
        let mac_tag = self.compute_mac(&approval_id, &action_digest, expires_at_ms);
        let ticket = PendingApproval {
            approval_id: approval_id.clone(),
            action,
            action_digest,
            mac_tag,
            expires_at_ms,
        };
        self.pending.insert(approval_id, ticket.clone());
        ticket
    }

    /// Verifies and consumes a pending approval ticket (single-use).
    pub fn consume(&mut self, approval_id: &str) -> Result<ActionCommand, ApprovalError> {
        let ticket = self
            .pending
            .remove(approval_id)
            .ok_or_else(|| ApprovalError::NotFound(approval_id.into()))?;
        let now = now_unix_ms();
        if now > ticket.expires_at_ms {
            return Err(ApprovalError::Expired);
        }
        let recomputed_digest = hash_action(&ticket.action);
        if recomputed_digest != ticket.action_digest {
            return Err(ApprovalError::ActionMismatch);
        }
        let expected_mac =
            self.compute_mac(&ticket.approval_id, &ticket.action_digest, ticket.expires_at_ms);
        if expected_mac != ticket.mac_tag {
            return Err(ApprovalError::InvalidSignature);
        }
        Ok(ticket.action)
    }

    pub fn cancel(&mut self, approval_id: &str) -> bool {
        self.pending.remove(approval_id).is_some()
    }

    pub fn clear_all(&mut self) {
        self.pending.clear();
    }

    fn compute_mac(&self, id: &str, digest: &[u8; 32], expires_at_ms: u64) -> Vec<u8> {
        let mut mac = HmacSha256::new_from_slice(&self.secret).expect("HMAC key size valid");
        mac.update(id.as_bytes());
        mac.update(digest);
        mac.update(&expires_at_ms.to_le_bytes());
        mac.finalize().into_bytes().to_vec()
    }
}

fn hash_action(action: &ActionCommand) -> [u8; 32] {
    let serialized = serde_json::to_vec(action).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(&serialized);
    hasher.finalize().into()
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
