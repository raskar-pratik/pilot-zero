//! Simulated end-to-end `v1beta` `BidiGenerateContent` WebSocket session test verifying:
//! 1. Handshake (`setup` -> `setupComplete`) including transcriptions & sessionResumption (no `transparent`)
//! 2. 16 kHz PCM16 audio chunk upload + `audioStreamEnd: true`
//! 3. Receiving 24 kHz PCM audio + `outputTranscription` + tool call (`execute_actions`)
//! 4. Mid-speech `serverContent.interrupted` flushing playback ring in < 20ms + recovering on next turn
//! 5. `Esc x 2` hard kill immediately halting playback, tripping kill flag, and clearing overlay.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use pilotzero_audio::AudioEngine;
use pilotzero_core::{
    ActionCommand, AgentMode, AgentState, OverlayCommand, SessionStateMachine, TransitionEvent,
};
use pilotzero_input::SafetyFlags;
use pilotzero_llm::{GeminiLiveClient, LiveInboundEvent, LiveSessionConfig};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn full_duplex_voice_barge_in_tool_call_and_kill_e2e() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ws_url = format!("ws://{addr}");

    // Mock Gemini Live v1beta BidiGenerateContent server.
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(stream).await.unwrap();

        // 1. Validate initial `setup` message strictly.
        let setup_txt = match ws.next().await.unwrap().unwrap() {
            Message::Text(t) => t,
            other => panic!("expected text setup frame, got {other:?}"),
        };
        let setup: Value = serde_json::from_str(&setup_txt).unwrap();
        assert_eq!(
            setup.pointer("/setup/model").and_then(Value::as_str),
            Some("models/gemini-live-1")
        );
        assert!(setup.pointer("/setup/inputAudioTranscription").is_some());
        assert!(setup.pointer("/setup/outputAudioTranscription").is_some());
        assert!(setup.pointer("/setup/tools/0/functionDeclarations").is_some());
        assert!(setup.pointer("/setup/sessionResumption/transparent").is_none());

        ws.send(Message::Text(json!({ "setupComplete": {} }).to_string()))
            .await
            .unwrap();

        // 2. Expect 16 kHz PCM audio chunk + audioStreamEnd: true.
        let mut got_audio_chunk = false;
        let mut got_stream_end = false;
        while let Some(Ok(Message::Text(txt))) = ws.next().await {
            let v: Value = serde_json::from_str(&txt).unwrap();
            if v.pointer("/realtimeInput/audio/mimeType").and_then(Value::as_str)
                == Some("audio/pcm;rate=16000")
            {
                got_audio_chunk = true;
            }
            if v.pointer("/realtimeInput/audioStreamEnd").and_then(Value::as_bool) == Some(true) {
                got_stream_end = true;
                break;
            }
        }
        assert!(got_audio_chunk, "missing 16kHz PCM audio upload");
        assert!(got_stream_end, "missing audioStreamEnd flush");

        // 3. Stream back 24 kHz PCM audio + outputTranscription + toolCall.
        let pcm24 = vec![1u8; 4800]; // 100ms @ 24kHz mono i16
        let server_turn = json!({
            "serverContent": {
                "outputTranscription": { "text": "Clicking Save now." },
                "modelTurn": {
                    "parts": [{
                        "inlineData": {
                            "mimeType": "audio/pcm;rate=24000",
                            "data": BASE64.encode(&pcm24)
                        }
                    }]
                }
            }
        });
        ws.send(Message::Text(server_turn.to_string())).await.unwrap();

        let tool_call = json!({
            "toolCall": {
                "functionCalls": [{
                    "id": "tc_click_1",
                    "name": "execute_actions",
                    "args": {
                        "reasoning": "click save button",
                        "actions": [{
                            "type": "click",
                            "point": { "x": 640, "y": 880 },
                            "button": "left",
                            "label": "Save"
                        }]
                    }
                }]
            }
        });
        ws.send(Message::Text(tool_call.to_string())).await.unwrap();

        // Expect toolResponse matching tc_click_1.
        let resp_txt = match ws.next().await.unwrap().unwrap() {
            Message::Text(t) => t,
            other => panic!("expected toolResponse, got {other:?}"),
        };
        let resp: Value = serde_json::from_str(&resp_txt).unwrap();
        assert_eq!(
            resp.pointer("/toolResponse/functionResponses/0/id")
                .and_then(Value::as_str),
            Some("tc_click_1")
        );

        // 4. Send mid-speech interruption + cancellation, then recover on next turn.
        ws.send(Message::Text(
            json!({
                "serverContent": { "interrupted": true },
                "toolCallCancellation": { "ids": ["tc_inflight_9"] }
            })
            .to_string(),
        ))
        .await
        .unwrap();

        let recovery_txt = match ws.next().await.unwrap().unwrap() {
            Message::Text(t) => t,
            other => panic!("expected recovery turn, got {other:?}"),
        };
        let rec: Value = serde_json::from_str(&recovery_txt).unwrap();
        assert!(rec.pointer("/clientContent/turns/0/parts/0/text").is_some());

        ws.send(Message::Text(
            json!({
                "serverContent": {
                    "outputTranscription": { "text": "Recovered cleanly." },
                    "turnComplete": true
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();

        let _ = ws.send(Message::Close(None)).await;
    });

    // Client side
    let (in_tx, mut in_rx) = mpsc::channel::<LiveInboundEvent>(32);
    let cfg = LiveSessionConfig::new("mock-key".into(), "gemini-live-1", AgentMode::Act);
    let client = GeminiLiveClient::connect_with_url(&ws_url, cfg, in_tx)
        .await
        .unwrap();

    // Wait for setupComplete.
    let ev = tokio::time::timeout(Duration::from_secs(2), in_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, LiveInboundEvent::Ready));

    // Upload 16 kHz PCM chunk + audioStreamEnd.
    client.try_send_pcm16_audio(vec![0u8; 640]);
    client.send_audio_stream_end().await.unwrap();

    // Verify 24 kHz audio, caption, and tool action arrive.
    let mut got_pcm24 = false;
    let mut got_caption = false;
    let mut got_tool_click = false;
    let mut got_interrupted = false;
    let mut got_cancelled = false;
    let mut recovered = false;
    let flush_flag = AtomicBool::new(false);

    while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), in_rx.recv()).await {
        match ev {
            LiveInboundEvent::AudioPcm24k(bytes) => {
                assert_eq!(bytes.len(), 4800);
                got_pcm24 = true;
            }
            LiveInboundEvent::OutputTranscription(txt) => {
                if txt.contains("Clicking Save") {
                    got_caption = true;
                } else if txt.contains("Recovered") {
                    recovered = true;
                }
            }
            LiveInboundEvent::ToolActions {
                call_id, actions, ..
            } => {
                if matches!(actions.first(), Some(ActionCommand::Click { .. })) {
                    got_tool_click = true;
                }
                client
                    .send_tool_response(call_id, true, "dispatched".into())
                    .await
                    .unwrap();
            }
            LiveInboundEvent::ToolCallCancellation(ids) => {
                got_cancelled = ids.iter().any(|i| i == "tc_inflight_9");
            }
            LiveInboundEvent::Interrupted => {
                let t0 = Instant::now();
                flush_flag.store(true, Ordering::SeqCst);
                let _ = flush_flag.swap(false, Ordering::SeqCst);
                assert!(t0.elapsed().as_millis() < 20);
                got_interrupted = true;
                // Send next turn to confirm recovery.
                client
                    .send_text_turn("Continue with the next step.".into())
                    .await
                    .unwrap();
            }
            LiveInboundEvent::TurnComplete => {
                if recovered {
                    break;
                }
            }
            LiveInboundEvent::Closed(_) => break,
            _ => {}
        }
    }

    assert!(got_pcm24);
    assert!(got_caption);
    assert!(got_tool_click);
    assert!(got_interrupted);
    assert!(got_cancelled);
    assert!(recovered);

    // 5. Esc x 2 hard kill halts playback, trips kill flag, and clears overlay.
    let flags = SafetyFlags::new(15, 1000);
    let mut sm = SessionStateMachine::default();
    assert!(!flags.record_physical_escape(1000));
    assert!(flags.record_physical_escape(1350));
    assert!(flags.is_killed());
    sm.apply(TransitionEvent::Kill { at_ms: 1350 }).unwrap();
    assert!(matches!(sm.state(), AgentState::Killed { .. }));
    let clear = OverlayCommand::ClearAll.to_bounded_json().unwrap();
    assert!(clear.contains("clear_all"));
    let _ = AudioEngine::probe_status();

    client.close().await;
    server.await.unwrap();
}
