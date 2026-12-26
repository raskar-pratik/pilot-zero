//! Fast (<15ms) deterministic semantic element matcher over an extracted `A11yTree`.

use pilotzero_core::{A11yNode, A11yTree, ActionCommand, MouseButton};

/// Result of a deterministic A11y fast-path resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct FastPathMatch {
    pub node: A11yNode,
    pub action: ActionCommand,
    pub confidence: f32,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntentKind {
    Click,
    Focus,
    TypeInto,
}

#[derive(Debug, Clone)]
struct ParsedIntent {
    kind: IntentKind,
    target: String,
    text_value: Option<String>,
}

/// Deterministic index over an `A11yTree` for instant semantic action grounding.
#[derive(Debug, Clone)]
pub struct A11yIndex<'a> {
    tree: &'a A11yTree,
}

impl<'a> A11yIndex<'a> {
    pub fn new(tree: &'a A11yTree) -> Self {
        Self { tree }
    }

    /// Attempts to resolve a natural-language user instruction deterministically
    /// against semantic A11y nodes. Returns `Some` only for high-confidence,
    /// unambiguous matches.
    pub fn resolve_instruction(&self, instruction: &str) -> Option<FastPathMatch> {
        let intent = parse_intent(instruction)?;
        let target_norm = normalize_label(&intent.target);
        if target_norm.is_empty() {
            return None;
        }

        let mut scored: Vec<(f32, &A11yNode)> = self
            .tree
            .nodes
            .iter()
            .filter(|n| n.is_enabled && !n.bounds.is_empty())
            .filter_map(|n| {
                let score = score_node(n, &target_norm, intent.kind);
                if score >= 0.72 {
                    Some((score, n))
                } else {
                    None
                }
            })
            .collect();

        if scored.is_empty() {
            return None;
        }

        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (best_score, best_node) = scored[0];

        // Ambiguity guard: if a runner-up is nearly identical, defer to visual grounding.
        if let Some((second_score, _)) = scored.get(1) {
            if best_score < 0.98 && (best_score - second_score) < 0.12 {
                return None;
            }
        }

        let action = match intent.kind {
            IntentKind::Click => {
                if best_node.can_invoke {
                    ActionCommand::InvokeA11y {
                        node_id: best_node.id,
                        name: best_node.name.clone(),
                    }
                } else {
                    ActionCommand::Click {
                        point: best_node.bounds.center(),
                        button: MouseButton::Left,
                        label: Some(best_node.name.clone()),
                    }
                }
            }
            IntentKind::Focus => ActionCommand::Click {
                point: best_node.bounds.center(),
                button: MouseButton::Left,
                label: Some(best_node.name.clone()),
            },
            IntentKind::TypeInto => {
                let value = intent.text_value.unwrap_or_default();
                if best_node.can_set_value && !best_node.is_password {
                    ActionCommand::SetValueA11y {
                        node_id: best_node.id,
                        name: best_node.name.clone(),
                        value,
                    }
                } else {
                    ActionCommand::TypeText {
                        text: value,
                        press_enter: false,
                    }
                }
            }
        };

        Some(FastPathMatch {
            node: best_node.clone(),
            action,
            confidence: best_score,
            reason: format!(
                "A11y exact/semantic match \"{}\" [{}] (score {:.2})",
                best_node.name, best_node.role, best_score
            ),
        })
    }

    /// Finds the best matching node closest to a normalized screen point.
    pub fn node_at_point(&self, x: u16, y: u16) -> Option<&'a A11yNode> {
        self.tree
            .nodes
            .iter()
            .filter(|n| {
                let r = n.bounds;
                x >= r.x && x <= r.x.saturating_add(r.width)
                    && y >= r.y && y <= r.y.saturating_add(r.height)
                    && !r.is_empty()
            })
            // Prefer smallest enclosing node (most specific control).
            .min_by_key(|n| (n.bounds.width as u32) * (n.bounds.height as u32))
    }

    pub fn focused_node(&self) -> Option<&'a A11yNode> {
        self.tree.nodes.iter().find(|n| n.is_focused)
    }
}

fn parse_intent(raw: &str) -> Option<ParsedIntent> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();

    // Type "<value>" into "<target>"
    for verb in ["type ", "enter ", "fill "] {
        if let Some(rest) = lower.strip_prefix(verb) {
            if let Some(idx) = rest.find(" into ") {
                let start = verb.len();
                let val = strip_quotes(&trimmed[start..start + idx]);
                let tgt = strip_quotes(&trimmed[start + idx + 6..]);
                let tgt = strip_role_suffix(tgt);
                if !val.is_empty() && !tgt.is_empty() {
                    return Some(ParsedIntent {
                        kind: IntentKind::TypeInto,
                        target: tgt.to_string(),
                        text_value: Some(val.to_string()),
                    });
                }
            }
        }
    }

    for verb in ["click on ", "click ", "press ", "tap ", "select ", "open "] {
        if lower.starts_with(verb) {
            let rest = strip_role_suffix(strip_quotes(&trimmed[verb.len()..]));
            if !rest.is_empty() {
                return Some(ParsedIntent {
                    kind: IntentKind::Click,
                    target: rest.to_string(),
                    text_value: None,
                });
            }
        }
    }

    for verb in ["focus ", "go to "] {
        if lower.starts_with(verb) {
            let rest = strip_role_suffix(strip_quotes(&trimmed[verb.len()..]));
            if !rest.is_empty() {
                return Some(ParsedIntent {
                    kind: IntentKind::Focus,
                    target: rest.to_string(),
                    text_value: None,
                });
            }
        }
    }

    None
}

fn strip_quotes(s: &str) -> &str {
    s.trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_start_matches("the ")
        .trim()
}

fn strip_role_suffix(s: &str) -> &str {
    let lower = s.to_ascii_lowercase();
    for suffix in [" button", " link", " tab", " menu item", " field", " input", " box"] {
        if lower.ends_with(suffix) && s.len() > suffix.len() {
            return s[..s.len() - suffix.len()].trim();
        }
    }
    s.trim()
}

fn normalize_label(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn score_node(node: &A11yNode, target: &str, kind: IntentKind) -> f32 {
    let name_norm = normalize_label(&node.name);
    let aid_norm = normalize_label(&node.automation_id);
    if name_norm.is_empty() && aid_norm.is_empty() {
        return 0.0;
    }

    let text_score = if name_norm == target || (!aid_norm.is_empty() && aid_norm == target) {
        0.95
    } else if !name_norm.is_empty() && name_norm.starts_with(target) {
        0.82
    } else if !name_norm.is_empty() && name_norm.contains(target) {
        let ratio = (target.len() as f32 / name_norm.len() as f32).min(1.0);
        0.65 + 0.2 * ratio
    } else {
        token_overlap(&name_norm, target)
    };

    if text_score < 0.55 {
        return 0.0;
    }

    let role = node.role.to_ascii_lowercase();
    let role_bonus = match kind {
        IntentKind::Click => {
            if matches!(
                role.as_str(),
                "button" | "hyperlink" | "link" | "menuitem" | "tabitem" | "checkbox" | "radiobutton"
            ) {
                0.08
            } else {
                0.0
            }
        }
        IntentKind::Focus | IntentKind::TypeInto => {
            if matches!(role.as_str(), "edit" | "document" | "combobox" | "searchbox") {
                0.10
            } else {
                -0.10
            }
        }
    };

    (text_score + role_bonus).clamp(0.0, 1.0)
}

fn token_overlap(a: &str, b: &str) -> f32 {
    let ta: Vec<&str> = a.split_whitespace().collect();
    let tb: Vec<&str> = b.split_whitespace().collect();
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let hits = tb.iter().filter(|t| ta.contains(t)).count();
    hits as f32 / tb.len() as f32 * 0.8
}
