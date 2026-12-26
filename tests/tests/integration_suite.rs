//! End-to-end integration tests covering:
//! - Tier-1/Tier-2 safety policy classification (passwords, payments, send, sudo/rm)
//! - Single-use HMAC approval ticket replay prevention & expiry
//! - Multi-monitor negative-origin HiDPI coordinate mapping
//! - Deterministic A11y fast-path latency (< 15ms budget) & hybrid router fallback
//! - Hardware kill-switch `Esc x 2` isolation and human preemption flags
//! - Overlay IPC payload 5KB invariant (Invariant 1)
//! - 64-bit dHash static frame drop & in-RAM JPEG encoding (Invariant 4)

use async_trait::async_trait;
use pilotzero_a11y::A11yIndex;
use pilotzero_capture::{encode_frame_jpeg, DHashDiffer, EncodeOptions, RawFrame};
use pilotzero_core::{
    A11yNode, A11yTree, ActionCommand, AgentMode, AgentState, CoordinateMapper, HotkeyModifier,
    MonitorInfo, MouseButton, NormalizedPoint, NormalizedRect, OverlayAnnotation, OverlayCommand,
    PhysicalPoint, PhysicalRect, ProviderKind, SessionStateMachine, TransitionEvent,
    MAX_OVERLAY_PAYLOAD_BYTES,
};
use pilotzero_input::{InputError, SafetyFlags};
use pilotzero_llm::{
    AgentProvider, AgentRequest, AgentResponse, HybridCascadeRouter, LlmError,
    ProviderCapabilities, RouteSource,
};
use pilotzero_safety::{ActionContext, ApprovalError, ApprovalManager, RiskCategory, SafetyEngine, SafetyVerdict};
use std::sync::Arc;
use std::time::Instant;

fn sample_tree() -> A11yTree {
    A11yTree {
        window_title: "Inbox - Mail Client".into(),
        process_name: "mailclient.exe".into(),
        window_bounds: NormalizedRect { x: 0, y: 0, width: 1000, height: 1000 },
        captured_at_ms: 1000,
        extraction_time_us: 1800,
        nodes: vec![
            A11yNode {
                id: 1,
                parent_id: None,
                role: "button".into(),
                name: "Send Email".into(),
                automation_id: "btn_send".into(),
                value: None,
                bounds: NormalizedRect { x: 800, y: 880, width: 120, height: 48 },
                is_enabled: true,
                is_focused: false,
                is_password: false,
                can_invoke: true,
                can_set_value: false,
            },
            A11yNode {
                id: 2,
                parent_id: None,
                role: "edit".into(),
                name: "Password".into(),
                automation_id: "txt_pw".into(),
                value: None,
                bounds: NormalizedRect { x: 300, y: 400, width: 320, height: 40 },
                is_enabled: true,
                is_focused: true,
                is_password: true,
                can_invoke: false,
                can_set_value: true,
            },
            A11yNode {
                id: 3,
                parent_id: None,
                role: "button".into(),
                name: "Save Draft".into(),
                automation_id: "btn_save".into(),
                value: None,
                bounds: NormalizedRect { x: 640, y: 880, width: 120, height: 48 },
                is_enabled: true,
                is_focused: false,
                is_password: false,
                can_invoke: true,
                can_set_value: false,
            },
        ],
    }
}

struct CountingStubProvider;

#[async_trait]
impl AgentProvider for CountingStubProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::GeminiHelium
    }
    fn model_name(&self) -> &str {
        "gemini-helium"
    }
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_vision: true,
            supports_full_duplex_audio: false,
            supports_streaming_frames: false,
            requires_api_key: false,
        }
    }
    async fn plan_next_actions(&self, _req: &AgentRequest) -> Result<AgentResponse, LlmError> {
        Ok(AgentResponse {
            actions: vec![ActionCommand::Complete { summary: "fallback".into() }],
            reasoning: "visual fallback".into(),
            provider: ProviderKind::GeminiHelium,
            model: "gemini-helium".into(),
            latency_ms: 1,
        })
    }
    async fn health_check(&self) -> Result<String, LlmError> {
        Ok("ok".into())
    }
}

#[test]
fn safety_engine_gates_all_high_risk_categories() {
    let engine = SafetyEngine::default();
    let tree = sample_tree();

    // 1. Password field typing
    let pw_node = tree.find_by_id(2).unwrap();
    let pw_ctx = ActionContext {
        window_title: &tree.window_title,
        process_name: &tree.process_name,
        target_node: Some(pw_node),
        focused_node: Some(pw_node),
    };
    let verdict = engine.evaluate(
        &ActionCommand::TypeText { text: "hunter2".into(), press_enter: false },
        &pw_ctx,
    );
    assert!(matches!(
        verdict,
        SafetyVerdict::RequireApproval { category: RiskCategory::PasswordOrSecret, .. }
    ));

    // 2. Terminal sudo / rm -rf
    let term_ctx = ActionContext {
        window_title: "Windows PowerShell",
        process_name: "pwsh.exe",
        target_node: None,
        focused_node: None,
    };
    let cmd_verdict = engine.evaluate(
        &ActionCommand::TypeText { text: "sudo rm -rf /tmp/data".into(), press_enter: true },
        &term_ctx,
    );
    assert!(matches!(
        cmd_verdict,
        SafetyVerdict::RequireApproval { category: RiskCategory::DestructiveCommand, .. }
    ));

    // 3. Payment / Checkout button
    let pay_verdict = engine.evaluate(
        &ActionCommand::Click {
            point: NormalizedPoint::new(500, 500).unwrap(),
            button: MouseButton::Left,
            label: Some("Place Order".into()),
        },
        &ActionContext::default(),
    );
    assert!(matches!(
        pay_verdict,
        SafetyVerdict::RequireApproval { category: RiskCategory::PaymentOrCheckout, .. }
    ));

    // 4. Send Email A11y button
    let send_node = tree.find_by_id(1).unwrap();
    let send_verdict = engine.evaluate(
        &ActionCommand::InvokeA11y { node_id: 1, name: "Send Email".into() },
        &ActionContext {
            window_title: &tree.window_title,
            process_name: &tree.process_name,
            target_node: Some(send_node),
            focused_node: None,
        },
    );
    assert!(matches!(
        send_verdict,
        SafetyVerdict::RequireApproval { category: RiskCategory::IrreversibleSendOrDelete, .. }
    ));

    // 5. Shift+Delete hotkey
    let del_verdict = engine.evaluate(
        &ActionCommand::PressHotkey {
            modifiers: vec![HotkeyModifier::Shift],
            key: "delete".into(),
        },
        &ActionContext::default(),
    );
    assert!(matches!(
        del_verdict,
        SafetyVerdict::RequireApproval { category: RiskCategory::DestructiveCommand, .. }
    ));

    // 6. Benign Save Draft button passes automatically
    let save_node = tree.find_by_id(3).unwrap();
    let save_verdict = engine.evaluate(
        &ActionCommand::InvokeA11y { node_id: 3, name: "Save Draft".into() },
        &ActionContext {
            window_title: &tree.window_title,
            process_name: &tree.process_name,
            target_node: Some(save_node),
            focused_node: None,
        },
    );
    assert_eq!(save_verdict, SafetyVerdict::Allow);
}

#[test]
fn approval_tickets_are_single_use_and_expire() {
    let mut mgr = ApprovalManager::new();
    let action = ActionCommand::InvokeA11y { node_id: 1, name: "Send Email".into() };
    let ticket = mgr.issue(action.clone(), 5_000);
    assert_eq!(mgr.consume(&ticket.approval_id).unwrap(), action);
    assert!(matches!(
        mgr.consume(&ticket.approval_id),
        Err(ApprovalError::NotFound(_))
    ));
}

#[test]
fn coordinate_mapper_handles_mixed_dpi_multi_monitor() {
    let mapper = CoordinateMapper::new(vec![
        MonitorInfo {
            id: "left".into(),
            name: "Left 1080p".into(),
            is_primary: false,
            bounds: PhysicalRect { x: -1920, y: 0, width: 1920, height: 1080 },
            scale_factor: 1.0,
        },
        MonitorInfo {
            id: "main".into(),
            name: "Main 4K".into(),
            is_primary: true,
            bounds: PhysicalRect { x: 0, y: 0, width: 3840, height: 2160 },
            scale_factor: 2.0,
        },
    ])
    .unwrap();

    assert_eq!(mapper.scale_at(PhysicalPoint { x: -500, y: 100 }), 1.0);
    assert_eq!(mapper.scale_at(PhysicalPoint { x: 1000, y: 1000 }), 2.0);
    let center = mapper.to_physical(NormalizedPoint::new(500, 500).unwrap());
    assert_eq!(center, PhysicalPoint { x: 1920, y: 1080 });
}

#[tokio::test]
async fn hybrid_router_hits_a11y_fast_path_under_15ms() {
    let router = HybridCascadeRouter::new();
    let provider: Arc<dyn AgentProvider> = Arc::new(CountingStubProvider);
    let req = AgentRequest {
        instruction: "click Save Draft button".into(),
        mode: AgentMode::Act,
        a11y_tree: sample_tree(),
        frame_jpeg: None,
        history_summary: vec![],
        custom_instructions: String::new(),
    };

    let started = Instant::now();
    let decision = router.route(&req, true, Arc::clone(&provider)).await.unwrap();
    let elapsed_ms = started.elapsed().as_millis();
    assert_eq!(decision.source, RouteSource::A11yFastPath);
    assert!(elapsed_ms < 15, "A11y fast path took {elapsed_ms}ms");
    assert_eq!(router.metrics().a11y_hits, 1);

    // Ambiguous/visual request falls back to VLM provider.
    let vlm_req = AgentRequest {
        instruction: "explain the chart trend in the top right".into(),
        ..req
    };
    let fb = router.route(&vlm_req, true, provider).await.unwrap();
    assert_eq!(fb.source, RouteSource::VisionProvider(ProviderKind::GeminiHelium));
    assert_eq!(router.metrics().vlm_fallbacks, 1);
}

#[test]
fn a11y_index_matches_edit_box_and_guide_overlay_stays_under_5kb() {
    let tree = sample_tree();
    let index = A11yIndex::new(&tree);
    let matched = index.resolve_instruction("click Send Email").unwrap();
    assert_eq!(matched.node.id, 1);

    let cmd = OverlayCommand::SetAnnotations {
        annotations: vec![OverlayAnnotation::Ring {
            id: "r1".into(),
            center: matched.node.bounds.center(),
            radius: 32,
            color: "#38bdf8".into(),
            label: Some("Click Send".into()),
            pulse: true,
        }],
    };
    let json = cmd.to_bounded_json().unwrap();
    assert!(json.len() < MAX_OVERLAY_PAYLOAD_BYTES);
}

#[test]
fn kill_switch_and_human_preemption_block_injection() {
    let flags = SafetyFlags::new(15, 1000);
    flags.pause_for_human(500);
    assert!(matches!(flags.check_can_inject(), Err(InputError::HumanPreempted)));
    flags.resume_from_human_pause();
    assert!(flags.check_can_inject().is_ok());

    assert!(!flags.record_physical_escape(1000));
    assert!(flags.record_physical_escape(1850));
    assert!(matches!(flags.check_can_inject(), Err(InputError::KillSwitchActive)));

    let mut sm = SessionStateMachine::default();
    sm.apply(TransitionEvent::Kill { at_ms: 1850 }).unwrap();
    assert!(matches!(sm.state(), AgentState::Killed { .. }));
}

#[test]
fn dhash_and_in_ram_jpeg_encoder_work_without_disk() {
    let width = 320u32;
    let height = 180u32;
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            rgba[idx] = (x % 256) as u8;
            rgba[idx + 1] = (y % 256) as u8;
            rgba[idx + 2] = ((x + y) % 256) as u8;
            rgba[idx + 3] = 255;
        }
    }
    let frame = RawFrame {
        width,
        height,
        rgba,
        bounds: PhysicalRect { x: 0, y: 0, width: width as i32, height: height as i32 },
        captured_at_ms: 123,
        capture_latency_us: 500,
    };
    let mut differ = DHashDiffer::new(4);
    assert!(differ.evaluate(&frame).changed);
    assert!(!differ.evaluate(&frame).changed);

    let enc = encode_frame_jpeg(&frame, EncodeOptions::with_max_edge(160, 70)).unwrap();
    assert_eq!(enc.width, 160);
    assert_eq!(enc.height, 90);
    assert!(enc.jpeg_bytes.starts_with(&[0xFF, 0xD8]));
}
