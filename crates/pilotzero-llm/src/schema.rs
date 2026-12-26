//! Shared system prompt and strict JSON action schema used across Gemini and Local VLM providers.

use pilotzero_core::{ActionCommand, AgentMode};
use serde_json::{json, Value};

/// Builds a concise, low-latency system instruction enforcing normalized `[0, 1000]` coordinates.
pub fn build_system_prompt(mode: AgentMode, custom_instructions: &str) -> String {
    let mode_block = match mode {
        AgentMode::Act => {
            "MODE: ACT (Autonomous Execution). Return minimal decisive action(s) to advance the user's goal. Start step 1 immediately when intent is clear. Prefer `invoke_a11y` or `set_value_a11y` whenever a semantic node ID is available and accurate; otherwise use normalized visual coordinates."
        }
        AgentMode::Guide => {
            "MODE: GUIDE (Visual Co-Pilot). NEVER move or click the user's cursor. ONLY emit `highlight`, `draw_circle`, `draw_arrow`, `callout`, `ask_user`, or `complete` to visually teach the user."
        }
    };

    let mut prompt = format!(
        "You are Pilot Zero, an ultra-low-latency desktop control & visual co-pilot agent.\n\
         {mode_block}\n\
         COORDINATES: Every x/y coordinate MUST be an integer in [0, 1000] relative to the current screen.\n\
         SAFETY: Never bypass password fields, destructive commands, payments, or send actions — emit the real target action with an accurate `label` so Pilot Zero's local Tier-2 Safety Gate can pause and ask the human.\n\
         OUTPUT FORMAT: Return STRICT JSON only (no markdown fences) matching:\n\
         {{\"reasoning\":\"<1 concise sentence>\",\"actions\":[<ActionCommand>...]}}\n\
         Valid ActionCommand variants:\n\
         - {{\"type\":\"click\",\"point\":{{\"x\":500,\"y\":500}},\"button\":\"left\",\"label\":\"...\"}}\n\
         - {{\"type\":\"double_click\",\"point\":{{\"x\":500,\"y\":500}},\"label\":\"...\"}}\n\
         - {{\"type\":\"right_click\",\"point\":{{\"x\":500,\"y\":500}},\"label\":\"...\"}}\n\
         - {{\"type\":\"drag\",\"from\":{{\"x\":100,\"y\":100}},\"to\":{{\"x\":400,\"y\":400}}}}\n\
         - {{\"type\":\"scroll\",\"point\":{{\"x\":500,\"y\":500}},\"direction\":\"down\",\"amount\":3}}\n\
         - {{\"type\":\"type_text\",\"text\":\"...\",\"press_enter\":false}}\n\
         - {{\"type\":\"press_hotkey\",\"modifiers\":[\"ctrl\"],\"key\":\"l\"}}\n\
         - {{\"type\":\"invoke_a11y\",\"node_id\":12,\"name\":\"Send\"}}\n\
         - {{\"type\":\"set_value_a11y\",\"node_id\":5,\"name\":\"Search\",\"value\":\"rust\"}}\n\
         - {{\"type\":\"highlight\",\"rect\":{{\"x\":100,\"y\":100,\"width\":200,\"height\":60}},\"label\":\"...\",\"color\":\"#38bdf8\"}}\n\
         - {{\"type\":\"draw_circle\",\"center\":{{\"x\":500,\"y\":500}},\"radius\":36,\"label\":\"...\",\"color\":\"#a78bfa\"}}\n\
         - {{\"type\":\"draw_arrow\",\"from\":{{\"x\":300,\"y\":300}},\"to\":{{\"x\":500,\"y\":500}},\"label\":\"Click here\",\"color\":\"#38bdf8\"}}\n\
         - {{\"type\":\"callout\",\"point\":{{\"x\":500,\"y\":500}},\"title\":\"Step 1\",\"body\":\"...\"}}\n\
         - {{\"type\":\"ask_user\",\"question\":\"...\"}}\n\
         - {{\"type\":\"complete\",\"summary\":\"...\"}}"
    );

    if !custom_instructions.trim().is_empty() {
        prompt.push_str("\nUSER CUSTOM INSTRUCTIONS:\n");
        prompt.push_str(custom_instructions.trim());
    }
    prompt
}

/// Gemini Live API tool declarations matching Pilot Zero's canonical action protocol.
pub fn gemini_live_tools() -> Value {
    json!([{
        "functionDeclarations": [
            {
                "name": "execute_actions",
                "description": "Execute one or more normalized [0,1000] desktop actions or Guide HUD overlays.",
                "parameters": {
                    "type": "OBJECT",
                    "properties": {
                        "reasoning": { "type": "STRING" },
                        "actions": {
                            "type": "ARRAY",
                            "items": {
                                "type": "OBJECT",
                                "properties": {
                                    "type": { "type": "STRING" },
                                    "point": { "type": "OBJECT", "properties": { "x": { "type": "INTEGER" }, "y": { "type": "INTEGER" } } },
                                    "rect": { "type": "OBJECT", "properties": { "x": { "type": "INTEGER" }, "y": { "type": "INTEGER" }, "width": { "type": "INTEGER" }, "height": { "type": "INTEGER" } } },
                                    "from": { "type": "OBJECT", "properties": { "x": { "type": "INTEGER" }, "y": { "type": "INTEGER" } } },
                                    "to": { "type": "OBJECT", "properties": { "x": { "type": "INTEGER" }, "y": { "type": "INTEGER" } } },
                                    "center": { "type": "OBJECT", "properties": { "x": { "type": "INTEGER" }, "y": { "type": "INTEGER" } } },
                                    "radius": { "type": "INTEGER" },
                                    "button": { "type": "STRING" },
                                    "direction": { "type": "STRING" },
                                    "amount": { "type": "INTEGER" },
                                    "text": { "type": "STRING" },
                                    "press_enter": { "type": "BOOLEAN" },
                                    "modifiers": { "type": "ARRAY", "items": { "type": "STRING" } },
                                    "key": { "type": "STRING" },
                                    "node_id": { "type": "INTEGER" },
                                    "name": { "type": "STRING" },
                                    "value": { "type": "STRING" },
                                    "label": { "type": "STRING" },
                                    "color": { "type": "STRING" },
                                    "title": { "type": "STRING" },
                                    "body": { "type": "STRING" },
                                    "question": { "type": "STRING" },
                                    "summary": { "type": "STRING" }
                                },
                                "required": ["type"]
                            }
                        }
                    },
                    "required": ["actions"]
                }
            }
        ]
    }])
}

/// Extracts `(reasoning, Vec<ActionCommand>)` robustly from raw model text, stripping optional fences.
pub fn parse_action_envelope(raw: &str) -> Result<(String, Vec<ActionCommand>), String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    let json_slice = match (trimmed.find('{'), trimmed.rfind('}')) {
        (Some(start), Some(end)) if end >= start => &trimmed[start..=end],
        _ => return Err(format!("no JSON object found in model output: {trimmed}")),
    };

    let val: Value = serde_json::from_str(json_slice)
        .map_err(|e| format!("JSON parse error: {e} (payload: {json_slice})"))?;

    let reasoning = val
        .get("reasoning")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let actions_val = val
        .get("actions")
        .cloned()
        .ok_or_else(|| "missing 'actions' array in model JSON".to_string())?;

    let actions: Vec<ActionCommand> = serde_json::from_value(actions_val)
        .map_err(|e| format!("failed to decode ActionCommand list: {e}"))?;

    Ok((reasoning, actions))
}

/// In Guide Mode, strips any accidental mutating cursor/keyboard actions as defense-in-depth.
pub fn enforce_guide_mode_filter(actions: Vec<ActionCommand>, mode: AgentMode) -> Vec<ActionCommand> {
    if mode != AgentMode::Guide {
        return actions;
    }
    actions
        .into_iter()
        .filter(|a| {
            matches!(
                a,
                ActionCommand::Highlight { .. }
                    | ActionCommand::DrawCircle { .. }
                    | ActionCommand::DrawArrow { .. }
                    | ActionCommand::Callout { .. }
                    | ActionCommand::ClearOverlay
                    | ActionCommand::AskUser { .. }
                    | ActionCommand::Complete { .. }
                    | ActionCommand::Wait { .. }
            )
        })
        .collect()
}
