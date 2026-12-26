#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Enable Per-Monitor V2 DPI awareness before any Tauri/WebView2 window is created.
    let _ = pilotzero_capture::enable_per_monitor_v2_dpi();
    let self_test = std::env::args().any(|a| a == "--self-test");
    pilotzero_app_lib::run(self_test);
}
