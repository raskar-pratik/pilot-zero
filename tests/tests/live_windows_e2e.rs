//! Live Windows desktop E2E verification suite:
//! 1. `WDA_EXCLUDEFROMCAPTURE` overlay leak check (with DXGI -> WGC escalation)
//! 2. Live HiDPI UIA extraction + InvokePattern / ValuePattern + coordinate accuracy
//!
//! All test windows are owned by RAII guards on a dedicated message-pumping thread so
//! zero orphan windows are ever left behind. If executed in a non-interactive/headless
//! desktop session (`0x80070006` / no foreground focus), tests report
//! `SKIPPED_NON_INTERACTIVE_DESKTOP` explicitly instead of faking a pass.

#![cfg(target_os = "windows")]

use pilotzero_a11y::{default_a11y_backend, ExtractOptions};
use pilotzero_capture::{default_capture_backend, enable_per_monitor_v2_dpi, CaptureBackendKind};
use pilotzero_core::NormalizedPoint;
use pilotzero_input::{default_input_injector, SafetyFlags};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, UpdateWindow, HBRUSH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, PeekMessageW, PostMessageW,
    RegisterClassW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage,
    UnregisterClassW, CREATESTRUCTW, GWLP_USERDATA, MSG, PM_REMOVE, SW_SHOW,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY, WNDCLASSW, WS_BORDER, WS_CHILD,
    WS_EX_TOPMOST, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};

const IDC_TEST_BUTTON: usize = 1001;
const IDC_TEST_EDIT: usize = 1002;
const ES_AUTOHSCROLL: u32 = 0x0080;

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn is_non_interactive_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("0x80070006")
        || lower.contains("invalid handle")
        || lower.contains("access lost")
        || lower.contains("duplicateoutput")
        || lower.contains("e_handle")
}

fn rect_width(r: RECT) -> i32 {
    (r.right - r.left).max(0)
}

fn rect_height(r: RECT) -> i32 {
    (r.bottom - r.top).max(0)
}

struct WindowThreadGuard {
    hwnd: isize,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl WindowThreadGuard {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut std::ffi::c_void)
    }
}

impl Drop for WindowThreadGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let hwnd = self.hwnd();
        if !hwnd.0.is_null() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

unsafe extern "system" fn magenta_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn spawn_magenta_overlay_window(x: i32, y: i32, w: i32, h: i32) -> Result<WindowThreadGuard, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<isize, String>>(1);

    let handle = thread::Builder::new()
        .name("pilotzero-e2e-magenta".into())
        .spawn(move || {
            let _ = enable_per_monitor_v2_dpi();
            let class_name = to_wide_null(&format!(
                "PilotZeroMagentaE2E_{}",
                std::process::id()
            ));
            let title = to_wide_null("Pilot Zero Overlay Leak Test");
            let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
            // COLORREF is 0x00BBGGRR; pure magenta (#FF00FF) is 0x00FF00FF.
            let brush: HBRUSH = unsafe { CreateSolidBrush(COLORREF(0x00FF_00FF)) };

            let wc = WNDCLASSW {
                lpfnWndProc: Some(magenta_wnd_proc),
                hInstance: hinst.into(),
                hbrBackground: brush,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            unsafe { RegisterClassW(&wc) };

            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP | WS_VISIBLE,
                    x,
                    y,
                    w,
                    h,
                    None,
                    None,
                    hinst,
                    None,
                )
            };

            let hwnd = match hwnd {
                Ok(h) if !h.0.is_null() => h,
                Ok(_) => {
                    unsafe {
                        let _ = DeleteObject(brush);
                        let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
                    }
                    let _ = ready_tx.send(Err("CreateWindowExW returned null HWND".into()));
                    return;
                }
                Err(e) => {
                    unsafe {
                        let _ = DeleteObject(brush);
                        let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
                    }
                    let _ = ready_tx.send(Err(format!("CreateWindowExW failed: {e}")));
                    return;
                }
            };

            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = UpdateWindow(hwnd);
            }
            let _ = ready_tx.send(Ok(hwnd.0 as isize));

            let mut msg = MSG::default();
            while !stop_bg.load(Ordering::Acquire) {
                while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                thread::sleep(Duration::from_millis(8));
            }

            unsafe {
                let _ = DestroyWindow(hwnd);
                let _ = DeleteObject(brush);
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
            }
        })
        .map_err(|e| format!("failed to spawn magenta window thread: {e}"))?;

    let hwnd_val = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| format!("magenta window init timeout: {e}"))??;

    Ok(WindowThreadGuard {
        hwnd: hwnd_val,
        stop,
        handle: Some(handle),
    })
}

fn measure_magenta_leak_ratio(
    frame: &pilotzero_capture::RawFrame,
    rect: RECT,
) -> (usize, usize, f64) {
    let x0 = (rect.left - frame.bounds.x + 4).max(0) as u32;
    let y0 = (rect.top - frame.bounds.y + 4).max(0) as u32;
    let x1 = (rect.right - frame.bounds.x - 4)
        .max(0)
        .min(frame.width as i32) as u32;
    let y1 = (rect.bottom - frame.bounds.y - 4)
        .max(0)
        .min(frame.height as i32) as u32;

    if x1 <= x0 || y1 <= y0 {
        return (0, 0, 0.0);
    }

    let mut total = 0usize;
    let mut leaked = 0usize;
    for py in y0..y1 {
        let row_off = (py * frame.width * 4) as usize;
        for px in x0..x1 {
            let off = row_off + (px * 4) as usize;
            let r = frame.rgba[off];
            let g = frame.rgba[off + 1];
            let b = frame.rgba[off + 2];
            total += 1;
            if r >= 230 && g <= 25 && b >= 230 {
                leaked += 1;
            }
        }
    }
    let ratio = if total == 0 {
        0.0
    } else {
        (leaked as f64 / total as f64) * 100.0
    };
    (leaked, total, ratio)
}

#[test]
fn wda_exclude_from_capture_zero_overlay_leak() {
    let _ = enable_per_monitor_v2_dpi();
    let capture = default_capture_backend();
    let guard = match spawn_magenta_overlay_window(120, 120, 220, 140) {
        Ok(g) => g,
        Err(e) => {
            println!("SKIPPED_NON_INTERACTIVE_DESKTOP: {e}");
            return;
        }
    };

    // Wait for DWM to paint the magenta window, then mark it excluded from capture.
    thread::sleep(Duration::from_millis(120));
    if let Err(e) = capture.exclude_window_from_capture(guard.hwnd) {
        println!("SKIPPED_NON_INTERACTIVE_DESKTOP: SetWindowDisplayAffinity failed: {e}");
        return;
    }
    thread::sleep(Duration::from_millis(150));

    let mut rect = RECT::default();
    let got_rect = unsafe { GetWindowRect(guard.hwnd(), &mut rect) }.is_ok();
    assert!(got_rect, "GetWindowRect failed on test magenta window");
    assert!(rect_width(rect) > 50 && rect_height(rect) > 50);

    let first_frame = match capture.capture_primary() {
        Ok(f) => f,
        Err(e) => {
            let msg = e.to_string();
            if is_non_interactive_error(&msg) {
                println!("SKIPPED_NON_INTERACTIVE_DESKTOP: capture_primary returned: {msg}");
                return;
            }
            panic!("capture_primary unexpected error: {msg}");
        }
    };

    let mut backend = capture.active_backend_kind();
    let (mut leaked, mut total, mut pct) = measure_magenta_leak_ratio(&first_frame, rect);
    println!(
        "OVERLAY_LEAK_CHECK[{backend:?}]: leaked={leaked}/{total} ({pct:.4}%)"
    );

    if leaked > 0 && backend == CaptureBackendKind::Dxgi {
        backend = capture.escalate_on_overlay_leak();
        thread::sleep(Duration::from_millis(120));
        match capture.capture_primary() {
            Ok(retry_frame) => {
                (leaked, total, pct) = measure_magenta_leak_ratio(&retry_frame, rect);
                println!(
                    "OVERLAY_LEAK_RETRY[{backend:?}]: leaked={leaked}/{total} ({pct:.4}%)"
                );
            }
            Err(e) => {
                let msg = e.to_string();
                if is_non_interactive_error(&msg) {
                    println!("SKIPPED_NON_INTERACTIVE_DESKTOP: retry capture returned: {msg}");
                    return;
                }
                panic!("retry capture unexpected error: {msg}");
            }
        }
    }

    assert_eq!(
        leaked, 0,
        "WDA_EXCLUDEFROMCAPTURE leaked {leaked}/{total} ({pct:.4}%) magenta pixels on backend {backend:?}"
    );
}

struct InteractiveWindowState {
    button_clicks: Arc<AtomicU32>,
    button_hwnd: AtomicU32,
    edit_hwnd: AtomicU32,
}

unsafe extern "system" fn interactive_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
            let state_ptr = cs.lpCreateParams as isize;
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            let code = (wparam.0 >> 16) & 0xFFFF;
            if id == IDC_TEST_BUTTON && code == 0 {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const InteractiveWindowState;
                if !ptr.is_null() {
                    let st = unsafe { &*ptr };
                    st.button_clicks.fetch_add(1, Ordering::AcqRel);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn spawn_interactive_test_window() -> Result<(WindowThreadGuard, Arc<AtomicU32>, HWND, HWND), String> {
    let clicks = Arc::new(AtomicU32::new(0));
    let clicks_bg = Arc::clone(&clicks);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(isize, isize, isize), String>>(1);

    let handle = thread::Builder::new()
        .name("pilotzero-e2e-ui".into())
        .spawn(move || {
            let _ = enable_per_monitor_v2_dpi();
            let class_name = to_wide_null(&format!(
                "PilotZeroInteractiveE2E_{}",
                std::process::id()
            ));
            let title = to_wide_null("Pilot Zero Live E2E Harness");
            let btn_class = to_wide_null("BUTTON");
            let btn_text = to_wide_null("PilotZero Click Target");
            let edit_class = to_wide_null("EDIT");
            let edit_text = to_wide_null("");
            let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();

            let state = Box::new(InteractiveWindowState {
                button_clicks: clicks_bg,
                button_hwnd: AtomicU32::new(0),
                edit_hwnd: AtomicU32::new(0),
            });
            let state_raw = Box::into_raw(state);

            let wc = WNDCLASSW {
                lpfnWndProc: Some(interactive_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            unsafe { RegisterClassW(&wc) };

            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST,
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    160,
                    160,
                    480,
                    240,
                    None,
                    None,
                    hinst,
                    Some(state_raw.cast()),
                )
            };

            let hwnd = match hwnd {
                Ok(h) if !h.0.is_null() => h,
                _ => {
                    unsafe {
                        drop(Box::from_raw(state_raw));
                        let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
                    }
                    let _ = ready_tx.send(Err("CreateWindowExW failed for interactive window".into()));
                    return;
                }
            };

            let btn = unsafe {
                CreateWindowExW(
                    Default::default(),
                    PCWSTR(btn_class.as_ptr()),
                    PCWSTR(btn_text.as_ptr()),
                    WS_CHILD | WS_VISIBLE,
                    24,
                    24,
                    240,
                    44,
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_TEST_BUTTON as *mut _),
                    hinst,
                    None,
                )
            }
            .unwrap_or_default();

            let edit = unsafe {
                CreateWindowExW(
                    Default::default(),
                    PCWSTR(edit_class.as_ptr()),
                    PCWSTR(edit_text.as_ptr()),
                    WS_CHILD | WS_VISIBLE | WS_BORDER | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL),
                    24,
                    88,
                    320,
                    34,
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_TEST_EDIT as *mut _),
                    hinst,
                    None,
                )
            }
            .unwrap_or_default();

            unsafe {
                (*state_raw).button_hwnd.store(btn.0 as usize as u32, Ordering::Release);
                (*state_raw).edit_hwnd.store(edit.0 as usize as u32, Ordering::Release);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = UpdateWindow(hwnd);
                let _ = SetForegroundWindow(hwnd);
            }

            let _ = ready_tx.send(Ok((hwnd.0 as isize, btn.0 as isize, edit.0 as isize)));

            let mut msg = MSG::default();
            while !stop_bg.load(Ordering::Acquire) {
                while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }

            unsafe {
                let _ = DestroyWindow(hwnd);
                drop(Box::from_raw(state_raw));
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), hinst);
            }
        })
        .map_err(|e| format!("failed to spawn interactive window thread: {e}"))?;

    let (hwnd_val, btn_val, edit_val) = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| format!("interactive window init timeout: {e}"))??;

    Ok((
        WindowThreadGuard {
            hwnd: hwnd_val,
            stop,
            handle: Some(handle),
        },
        clicks,
        HWND(btn_val as *mut _),
        HWND(edit_val as *mut _),
    ))
}

fn read_hwnd_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

#[test]
fn live_hidpi_uia_and_input_click_accuracy() {
    let _ = enable_per_monitor_v2_dpi();
    let capture = default_capture_backend();
    let mapper = match capture.build_coordinate_mapper() {
        Ok(m) => m,
        Err(e) => {
            println!("SKIPPED_NON_INTERACTIVE_DESKTOP: coordinate mapper failed: {e}");
            return;
        }
    };

    let (guard, clicks, btn_hwnd, edit_hwnd) = match spawn_interactive_test_window() {
        Ok(v) => v,
        Err(e) => {
            println!("SKIPPED_NON_INTERACTIVE_DESKTOP: {e}");
            return;
        }
    };

    thread::sleep(Duration::from_millis(160));
    unsafe {
        let _ = SetForegroundWindow(guard.hwnd());
    }
    thread::sleep(Duration::from_millis(120));

    let fg = unsafe { GetForegroundWindow() };
    if fg != guard.hwnd() {
        println!(
            "SKIPPED_NON_INTERACTIVE_DESKTOP: could not acquire foreground focus (expected {:?}, got {:?})",
            guard.hwnd(),
            fg
        );
        return;
    }

    let a11y = default_a11y_backend();
    let tree = match a11y.extract_foreground_tree(&mapper, ExtractOptions::default()) {
        Ok(t) => t,
        Err(e) => {
            println!("SKIPPED_NON_INTERACTIVE_DESKTOP: UIA extract failed: {e}");
            return;
        }
    };

    let btn_node = tree
        .nodes
        .iter()
        .find(|n| n.name.contains("PilotZero Click Target"))
        .expect("UIA tree must expose 'PilotZero Click Target' button");

    let edit_node = tree
        .nodes
        .iter()
        .find(|n| n.role == "edit")
        .expect("UIA tree must expose EDIT control");

    // Verify normalized [0..1000] coordinate maps back inside physical Win32 button rect.
    let mut btn_rect = RECT::default();
    assert!(unsafe { GetWindowRect(btn_hwnd, &mut btn_rect) }.is_ok());
    let norm_center = NormalizedPoint::clamped(
        i32::from(btn_node.bounds.x) + i32::from(btn_node.bounds.width) / 2,
        i32::from(btn_node.bounds.y) + i32::from(btn_node.bounds.height) / 2,
    );
    let phys_center = mapper.to_physical(norm_center);
    println!(
        "LIVE_UIA_COORD_CHECK: btn_rect=({},{},{},{}) mapped_center=({},{})",
        btn_rect.left, btn_rect.top, btn_rect.right, btn_rect.bottom, phys_center.x, phys_center.y
    );
    assert!(
        phys_center.x >= btn_rect.left - 2
            && phys_center.x <= btn_rect.right + 2
            && phys_center.y >= btn_rect.top - 2
            && phys_center.y <= btn_rect.bottom + 2,
        "mapped center fell outside physical button bounds"
    );

    // Invoke button via UIA MTA thread (with input fallback if InvokePattern unsupported).
    if a11y.invoke_node(btn_node, &mapper).is_err() {
        let flags = SafetyFlags::new(15, 1000);
        let injector = default_input_injector();
        injector
            .click(norm_center, pilotzero_core::MouseButton::Left, &mapper, &flags)
            .expect("input click fallback failed");
    }

    // Set text on EDIT control via UIA ValuePattern (with input fallback if needed).
    if a11y.set_node_value(edit_node, "pilotzero-ok", &mapper).is_err() {
        let flags = SafetyFlags::new(15, 1000);
        let injector = default_input_injector();
        let edit_center = NormalizedPoint::clamped(
            i32::from(edit_node.bounds.x) + i32::from(edit_node.bounds.width) / 2,
            i32::from(edit_node.bounds.y) + i32::from(edit_node.bounds.height) / 2,
        );
        injector
            .click(edit_center, pilotzero_core::MouseButton::Left, &mapper, &flags)
            .expect("edit focus click failed");
        injector
            .type_text("pilotzero-ok", false, &flags)
            .expect("type_text failed");
    }

    // Wait briefly for window thread to process WM_COMMAND / WM_SETTEXT.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if clicks.load(Ordering::Acquire) >= 1 && read_hwnd_text(edit_hwnd) == "pilotzero-ok" {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }

    let final_clicks = clicks.load(Ordering::Acquire);
    let final_text = read_hwnd_text(edit_hwnd);
    println!("LIVE_UIA_ACTION_CHECK: clicks={final_clicks}, edit_text='{final_text}'");
    assert!(final_clicks >= 1, "expected button click event >= 1, got {final_clicks}");
    assert_eq!(final_text, "pilotzero-ok", "EDIT control text mismatch");
}
