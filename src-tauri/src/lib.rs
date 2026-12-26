//! Tauri v2 application entry, multi-window setup, Per-Monitor V2 DPI awareness,
//! single-instance guard, native system tray with hide-to-tray, configurable live hotkey,
//! autostart plugin, OS capture exclusion, `--self-test` CLI, and typed IPC handlers.

mod runtime;
mod secrets;

use pilotzero_core::{AgentMode, AgentSettings, InputModality, ProviderKind, UiStateSnapshot};
use pilotzero_llm::DiscoveredLocalModel;
use runtime::RuntimeCoordinator;
use secrets::{SecretSlot, SecretStatus};
use std::sync::Arc;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, State, WebviewUrl, WebviewWindowBuilder,
    WindowEvent,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartManagerExt};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tracing::info;

struct AppState {
    runtime: Arc<RuntimeCoordinator>,
}

#[tauri::command]
async fn get_snapshot(state: State<'_, AppState>) -> Result<UiStateSnapshot, String> {
    Ok(state.runtime.get_snapshot().await)
}

#[tauri::command]
async fn submit_instruction(state: State<'_, AppState>, text: String) -> Result<(), String> {
    state.runtime.submit_instruction(text).await
}

#[tauri::command]
async fn set_mode(state: State<'_, AppState>, mode: AgentMode) -> Result<(), String> {
    state.runtime.set_mode(mode).await;
    Ok(())
}

#[tauri::command]
async fn set_modality(state: State<'_, AppState>, modality: InputModality) -> Result<(), String> {
    state.runtime.set_modality(modality).await
}

#[tauri::command]
async fn set_provider(state: State<'_, AppState>, provider: ProviderKind) -> Result<(), String> {
    state.runtime.set_provider(provider).await;
    Ok(())
}

#[tauri::command]
fn set_mic_muted(state: State<'_, AppState>, muted: bool) -> Result<(), String> {
    state.runtime.set_mic_muted(muted);
    Ok(())
}

#[tauri::command]
fn push_mic_pcm16(state: State<'_, AppState>, pcm16: Vec<u8>) -> Result<(), String> {
    state.runtime.push_mic_pcm16(pcm16);
    Ok(())
}

#[tauri::command]
async fn approve_action(state: State<'_, AppState>, approval_id: String) -> Result<(), String> {
    state.runtime.approve_action(approval_id).await
}

#[tauri::command]
async fn reject_action(state: State<'_, AppState>, approval_id: String) -> Result<(), String> {
    state.runtime.reject_action(approval_id).await;
    Ok(())
}

#[tauri::command]
async fn resume_session(state: State<'_, AppState>) -> Result<(), String> {
    state.runtime.resume_session().await;
    Ok(())
}

#[tauri::command]
async fn trigger_kill_switch(state: State<'_, AppState>) -> Result<(), String> {
    state.runtime.trigger_kill_switch().await;
    Ok(())
}

#[tauri::command]
async fn reset_session(state: State<'_, AppState>) -> Result<(), String> {
    state.runtime.reset_session().await;
    Ok(())
}

#[tauri::command]
async fn get_settings(state: State<'_, AppState>) -> Result<AgentSettings, String> {
    Ok(state.runtime.get_settings().await)
}

#[tauri::command]
async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AgentSettings,
) -> Result<(), String> {
    let hotkey = settings.global_hotkey.clone();
    let autostart = settings.autostart_enabled;
    let recording_mode = settings.recording_mode;
    state.runtime.update_settings(settings).await?;
    let _ = apply_global_hotkey(&app, &hotkey);
    apply_autostart(&app, autostart);
    apply_window_capture_affinity(&app, &state.runtime, recording_mode);
    Ok(())
}

#[tauri::command]
async fn set_recording_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    state.runtime.set_recording_mode(enabled).await;
    apply_window_capture_affinity(&app, &state.runtime, enabled);
    Ok(())
}

#[tauri::command]
async fn run_ui_preview(state: State<'_, AppState>) -> Result<(), String> {
    state.runtime.run_ui_preview().await
}

#[tauri::command]
fn set_global_hotkey(app: AppHandle, hotkey: String) -> Result<(), String> {
    apply_global_hotkey(&app, &hotkey)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    apply_autostart(&app, enabled);
    Ok(())
}

#[tauri::command]
fn get_secret_status() -> SecretStatus {
    secrets::status()
}

#[tauri::command]
async fn save_secret(
    state: State<'_, AppState>,
    slot: SecretSlot,
    value: String,
) -> Result<SecretStatus, String> {
    secrets::set_secret(slot, &value).map_err(|e| e.to_string())?;
    state.runtime.refresh_onboarding_status().await;
    state.runtime.emit_current_snapshot().await;
    Ok(secrets::status())
}

#[tauri::command]
async fn delete_secret(
    state: State<'_, AppState>,
    slot: SecretSlot,
) -> Result<SecretStatus, String> {
    secrets::delete_secret(slot).map_err(|e| e.to_string())?;
    state.runtime.refresh_onboarding_status().await;
    state.runtime.emit_current_snapshot().await;
    Ok(secrets::status())
}

#[tauri::command]
async fn check_provider_health(state: State<'_, AppState>) -> Result<String, String> {
    state.runtime.check_provider_health().await
}

#[tauri::command]
async fn discover_local_models(
    state: State<'_, AppState>,
) -> Result<Vec<DiscoveredLocalModel>, String> {
    Ok(state.runtime.discover_local_models().await)
}

#[tauri::command]
async fn pull_ollama_model(state: State<'_, AppState>, model_tag: String) -> Result<(), String> {
    state.runtime.pull_ollama_model_stream(model_tag).await
}

#[tauri::command]
fn open_settings_window(app: AppHandle) -> Result<(), String> {
    ensure_settings_window(&app, true)
}

fn ensure_settings_window(app: &AppHandle, show: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("settings") {
        if show {
            let _ = win.show();
            let _ = win.set_focus();
        }
        return Ok(());
    }
    WebviewWindowBuilder::new(
        app,
        "settings",
        WebviewUrl::App("src/windows/settings/index.html".into()),
    )
    .title("Pilot Zero Settings")
    .inner_size(740.0, 680.0)
    .min_inner_size(600.0, 480.0)
    .resizable(true)
    .visible(show)
    .center()
    .build()
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn resize_command_pill(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    if let Some(pill) = app.get_webview_window("command-pill") {
        pill.set_size(LogicalSize::new(
            width.clamp(420.0, 760.0),
            height.clamp(68.0, 340.0),
        ))
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn reveal_command_pill(app: &AppHandle) {
    if let Some(pill) = app.get_webview_window("command-pill") {
        let _ = pill.show();
        let _ = pill.set_focus();
    }
}

fn toggle_command_pill(app: &AppHandle) {
    if let Some(pill) = app.get_webview_window("command-pill") {
        if pill.is_visible().unwrap_or(false) && pill.is_focused().unwrap_or(false) {
            let _ = pill.hide();
        } else {
            let _ = pill.show();
            let _ = pill.set_focus();
        }
    }
}

fn apply_window_capture_affinity(
    app: &AppHandle,
    runtime: &RuntimeCoordinator,
    recording_mode: bool,
) {
    let excluded = !recording_mode;
    #[cfg(target_os = "windows")]
    for label in ["overlay-hud", "command-pill"] {
        if let Some(win) = app.get_webview_window(label) {
            if let Ok(hwnd) = win.hwnd() {
                runtime.set_window_capture_excluded(hwnd.0 as isize, excluded);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, runtime, excluded);
    }
}

fn position_and_harden_windows(app: &AppHandle, runtime: &RuntimeCoordinator) {
    if let Some(overlay) = app.get_webview_window("overlay-hud") {
        let _ = overlay.set_ignore_cursor_events(true);
        if let Ok(Some(mon)) = overlay.primary_monitor() {
            let scale = mon.scale_factor();
            let size = mon.size().to_logical::<f64>(scale);
            let pos = mon.position().to_logical::<f64>(scale);
            let _ = overlay.set_position(LogicalPosition::new(pos.x, pos.y));
            let _ = overlay.set_size(LogicalSize::new(size.width, size.height));
        }
        #[cfg(target_os = "windows")]
        if let Ok(hwnd) = overlay.hwnd() {
            runtime.exclude_window_handle(hwnd.0 as isize);
        }
    }

    if let Some(pill) = app.get_webview_window("command-pill") {
        if let Ok(Some(mon)) = pill.primary_monitor() {
            let scale = mon.scale_factor();
            let size = mon.size().to_logical::<f64>(scale);
            let pos = mon.position().to_logical::<f64>(scale);
            let pill_w = 620.0;
            let x = pos.x + (size.width - pill_w) / 2.0;
            let y = pos.y + 18.0;
            let _ = pill.set_position(LogicalPosition::new(x, y));
            let _ = pill.set_size(LogicalSize::new(pill_w, 76.0));
        }
        #[cfg(target_os = "windows")]
        if let Ok(hwnd) = pill.hwnd() {
            runtime.exclude_window_handle(hwnd.0 as isize);
        }
    }
}

fn parse_hotkey(label: &str) -> Shortcut {
    match label.trim().to_ascii_lowercase().as_str() {
        "alt+space" | "option+space" => Shortcut::new(Some(Modifiers::ALT), Code::Space),
        "ctrl+space" | "control+space" => Shortcut::new(Some(Modifiers::CONTROL), Code::Space),
        _ => Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space),
    }
}

fn apply_global_hotkey(app: &AppHandle, hotkey_label: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let shortcut = parse_hotkey(hotkey_label);
    let handle = app.clone();
    gs.on_shortcut(shortcut, move |_app, _sc, event| {
        if event.state == ShortcutState::Pressed {
            toggle_command_pill(&handle);
        }
    })
    .map_err(|e| format!("failed to register hotkey '{hotkey_label}': {e}"))
}

fn apply_autostart(app: &AppHandle, enabled: bool) {
    let mgr = app.autolaunch();
    if enabled {
        let _ = mgr.enable();
    } else {
        let _ = mgr.disable();
    }
}

fn build_system_tray(app: &AppHandle, runtime: Arc<RuntimeCoordinator>) -> tauri::Result<()> {
    let toggle_item = MenuItemBuilder::with_id("toggle", "Toggle Command Pill").build(app)?;
    let mode_item = MenuItemBuilder::with_id("mode", "Mode: Act / Guide").build(app)?;
    let mute_item = MenuItemBuilder::with_id("mute", "Mute / Unmute Microphone").build(app)?;
    let settings_item = MenuItemBuilder::with_id("settings", "Settings").build(app)?;
    let quit_item = MenuItemBuilder::with_id("quit", "Quit Pilot Zero").build(app)?;

    let menu = MenuBuilder::new(app)
        .items(&[
            &toggle_item,
            &mode_item,
            &mute_item,
            &settings_item,
            &quit_item,
        ])
        .build()?;

    let mut builder = TrayIconBuilder::with_id("pilotzero-tray")
        .menu(&menu)
        .tooltip("Pilot Zero (Ctrl+Shift+Space)")
        .on_menu_event(move |app_handle, ev| match ev.id().as_ref() {
            "toggle" => toggle_command_pill(app_handle),
            "mode" => {
                let rt = Arc::clone(&runtime);
                tauri::async_runtime::spawn(async move {
                    let next = match rt.active_mode().await {
                        AgentMode::Act => AgentMode::Guide,
                        AgentMode::Guide => AgentMode::Act,
                    };
                    rt.set_mode(next).await;
                });
            }
            "mute" => {
                let next = !runtime.is_mic_muted();
                runtime.set_mic_muted(next);
                let rt = Arc::clone(&runtime);
                tauri::async_runtime::spawn(async move {
                    rt.emit_current_snapshot().await;
                });
            }
            "settings" => {
                let _ = ensure_settings_window(app_handle, true);
            }
            "quit" => {
                app_handle.exit(0);
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _ = builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run(self_test: bool) {
    let _ = pilotzero_capture::enable_per_monitor_v2_dpi();

    if !self_test {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "pilotzero=info,warn".into()),
            )
            .try_init();
    }

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![]),
        ));

    if !self_test {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            reveal_command_pill(app);
        }));
    }

    builder
        .on_window_event(|window, event| {
            // Suppress close on Settings/Pill so Pilot Zero stays resident in the system tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let label = window.label();
                if label == "command-pill" || label == "settings" {
                    let _ = window.hide();
                    api.prevent_close();
                }
            }
        })
        .setup(move |app| {
            let runtime = Arc::new(RuntimeCoordinator::start(app.handle().clone()));
            position_and_harden_windows(app.handle(), &runtime);

            if self_test {
                let _ = ensure_settings_window(app.handle(), false);
                let mut labels: Vec<String> = app.webview_windows().keys().cloned().collect();
                labels.sort();
                let rt = Arc::clone(&runtime);
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    rt.emit_current_snapshot().await;
                    let report = rt.run_self_test(labels).await;
                    let ok = report
                        .get("ok")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    if let Ok(pretty) = serde_json::to_string_pretty(&report) {
                        println!("{pretty}");
                    }
                    handle.exit(if ok { 0 } else { 1 });
                });
            } else {
                let _ = apply_global_hotkey(app.handle(), "Ctrl+Shift+Space");
                let _ = build_system_tray(app.handle(), Arc::clone(&runtime));
                let rt_onboard = Arc::clone(&runtime);
                tauri::async_runtime::spawn(async move {
                    rt_onboard.refresh_onboarding_status().await;
                    rt_onboard.emit_current_snapshot().await;
                });
            }

            app.manage(AppState { runtime });
            if !self_test {
                info!("Pilot Zero v{} runtime initialized", env!("CARGO_PKG_VERSION"));
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            submit_instruction,
            set_mode,
            set_modality,
            set_provider,
            set_mic_muted,
            push_mic_pcm16,
            approve_action,
            reject_action,
            resume_session,
            trigger_kill_switch,
            reset_session,
            get_settings,
            update_settings,
            set_global_hotkey,
            set_autostart,
            set_recording_mode,
            run_ui_preview,
            get_secret_status,
            save_secret,
            delete_secret,
            check_provider_health,
            discover_local_models,
            pull_ollama_model,
            open_settings_window,
            resize_command_pill,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Pilot Zero Tauri application");
}
