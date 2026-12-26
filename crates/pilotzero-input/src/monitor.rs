//! Independent OS thread listening for physical human input to enforce:
//! - Human-priority preemption (<5ms on >15px mouse move or keypress)
//! - Unconditional `Esc x 2` hard kill switch within 1000ms
//! - Global `Enter` / `Esc` capture when a Tier-2 safety approval banner is shown
//!
//! Hook Safety Contract (Invariant 6):
//! `WH_KEYBOARD_LL` and `WH_MOUSE_LL` callbacks perform STRICTLY lock-free atomic reads/writes:
//! NO heap allocations, NO mutex/rwlock acquisition, NO logging, NO blocking channel sends.

use crate::safety_flags::SafetyFlags;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyMonitorEvent {
    HumanPreempt { reason: String, at_ms: u64 },
    KillSwitch { at_ms: u64 },
    ApprovalConfirmKey { at_ms: u64 },
    ApprovalCancelKey { at_ms: u64 },
}

/// Handle to the isolated OS safety hook thread.
#[derive(Debug)]
pub struct HumanSafetyMonitor {
    flags: Arc<SafetyFlags>,
    thread_id: u32,
    #[cfg(target_os = "windows")]
    relay_stop: Arc<std::sync::atomic::AtomicBool>,
}

impl HumanSafetyMonitor {
    pub fn start(
        flags: Arc<SafetyFlags>,
        tx: mpsc::Sender<SafetyMonitorEvent>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            let (id_tx, id_rx) = std::sync::mpsc::channel();
            let flags_clone = Arc::clone(&flags);
            let relay_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let relay_stop_clone = Arc::clone(&relay_stop);

            std::thread::Builder::new()
                .name("pilotzero-killswitch".into())
                .spawn(move || windows_hook::run_loop(flags_clone, tx, relay_stop_clone, id_tx))
                .map_err(|e| format!("failed to spawn killswitch thread: {e}"))?;
            let thread_id = id_rx
                .recv()
                .map_err(|e| format!("killswitch thread failed during init: {e}"))??;
            Ok(Self {
                flags,
                thread_id,
                relay_stop,
            })
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = tx;
            Ok(Self {
                flags,
                thread_id: 0,
            })
        }
    }

    pub fn flags(&self) -> Arc<SafetyFlags> {
        Arc::clone(&self.flags)
    }

    pub fn thread_id(&self) -> u32 {
        self.thread_id
    }
}

impl Drop for HumanSafetyMonitor {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        {
            self.relay_stop
                .store(true, std::sync::atomic::Ordering::Release);
            if self.thread_id != 0 {
                windows_hook::stop_loop(self.thread_id);
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_hook {
    use super::SafetyMonitorEvent;
    use crate::now_unix_ms;
    use crate::safety_flags::SafetyFlags;
    use once_cell::sync::OnceCell;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicU8, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::mpsc;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, PostThreadMessageW, SetWindowsHookExW,
        TranslateMessage, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED,
        MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_MOUSEMOVE, WM_QUIT,
        WM_SYSKEYDOWN,
    };

    // Atomic event mailbox bits written exclusively by lock-free hook callbacks.
    const BIT_KILL_SWITCH: u8 = 1 << 0;
    const BIT_PREEMPT_ESC: u8 = 1 << 1;
    const BIT_PREEMPT_KEY: u8 = 1 << 2;
    const BIT_PREEMPT_MOUSE: u8 = 1 << 3;
    const BIT_APPROVAL_CONFIRM: u8 = 1 << 4;
    const BIT_APPROVAL_CANCEL: u8 = 1 << 5;

    struct HookState {
        flags: Arc<SafetyFlags>,
        has_last_pos: AtomicBool,
        last_x: AtomicI32,
        last_y: AtomicI32,
        pending_bits: AtomicU8,
        pending_ms: AtomicU64,
    }

    static HOOK_STATE: OnceCell<HookState> = OnceCell::new();

    /// Strictly lock-free, zero-allocation, zero-logging keyboard hook callback.
    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let msg = wparam.0 as u32;
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
                // Strictly ignore synthetic events injected by Pilot Zero itself.
                let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
                if !is_injected {
                    if let Some(state) = HOOK_STATE.get() {
                        let now = now_unix_ms();
                        let vk = kb.vkCode as u16;
                        if vk == VK_ESCAPE.0 {
                            if state.flags.record_physical_escape(now) {
                                state.pending_ms.store(now, Ordering::Relaxed);
                                state
                                    .pending_bits
                                    .fetch_or(BIT_KILL_SWITCH, Ordering::Release);
                            } else if state.flags.is_awaiting_approval() {
                                state.pending_ms.store(now, Ordering::Relaxed);
                                state
                                    .pending_bits
                                    .fetch_or(BIT_APPROVAL_CANCEL, Ordering::Release);
                            } else if state.flags.is_agent_active() {
                                state.flags.pause_for_human(now);
                                state.pending_ms.store(now, Ordering::Relaxed);
                                state
                                    .pending_bits
                                    .fetch_or(BIT_PREEMPT_ESC, Ordering::Release);
                            }
                        } else if vk == VK_RETURN.0 && state.flags.is_awaiting_approval() {
                            state.pending_ms.store(now, Ordering::Relaxed);
                            state
                                .pending_bits
                                .fetch_or(BIT_APPROVAL_CONFIRM, Ordering::Release);
                        } else if state.flags.is_agent_active()
                            && !state.flags.is_awaiting_approval()
                        {
                            state.flags.pause_for_human(now);
                            state.pending_ms.store(now, Ordering::Relaxed);
                            state
                                .pending_bits
                                .fetch_or(BIT_PREEMPT_KEY, Ordering::Release);
                        }
                    }
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Strictly lock-free, zero-allocation, zero-logging mouse hook callback.
    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 == WM_MOUSEMOVE {
            let ms = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let is_injected = (ms.flags & LLMHF_INJECTED) != 0;
            if !is_injected {
                if let Some(state) = HOOK_STATE.get() {
                    let x = ms.pt.x;
                    let y = ms.pt.y;
                    let had_prev = state.has_last_pos.swap(true, Ordering::Relaxed);
                    let prev_x = state.last_x.swap(x, Ordering::Relaxed);
                    let prev_y = state.last_y.swap(y, Ordering::Relaxed);

                    if had_prev
                        && state.flags.is_agent_active()
                        && !state.flags.is_awaiting_approval()
                    {
                        let dx = (x - prev_x) as i64;
                        let dy = (y - prev_y) as i64;
                        let thresh = state.flags.preemption_distance_px() as i64;
                        if (dx * dx + dy * dy) > (thresh * thresh) {
                            let now = now_unix_ms();
                            state.flags.pause_for_human(now);
                            state.pending_ms.store(now, Ordering::Relaxed);
                            state
                                .pending_bits
                                .fetch_or(BIT_PREEMPT_MOUSE, Ordering::Release);
                        }
                    }
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Companion relay thread that converts lock-free atomic flags into UI/runtime events
    /// outside the Win32 low-level hook callback context (<= 2ms latency).
    fn spawn_relay_thread(tx: mpsc::Sender<SafetyMonitorEvent>, stop: Arc<AtomicBool>) {
        let _ = std::thread::Builder::new()
            .name("pilotzero-safety-relay".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Some(state) = HOOK_STATE.get() {
                        let bits = state.pending_bits.swap(0, Ordering::AcqRel);
                        if bits != 0 {
                            let at_ms = state.pending_ms.load(Ordering::Relaxed);
                            if (bits & BIT_KILL_SWITCH) != 0 {
                                let _ = tx.try_send(SafetyMonitorEvent::KillSwitch { at_ms });
                            }
                            if (bits & BIT_APPROVAL_CANCEL) != 0 {
                                let _ =
                                    tx.try_send(SafetyMonitorEvent::ApprovalCancelKey { at_ms });
                            }
                            if (bits & BIT_APPROVAL_CONFIRM) != 0 {
                                let _ =
                                    tx.try_send(SafetyMonitorEvent::ApprovalConfirmKey { at_ms });
                            }
                            if (bits & BIT_PREEMPT_ESC) != 0 {
                                let _ = tx.try_send(SafetyMonitorEvent::HumanPreempt {
                                    reason: "Physical Esc pressed".into(),
                                    at_ms,
                                });
                            }
                            if (bits & BIT_PREEMPT_KEY) != 0 {
                                let _ = tx.try_send(SafetyMonitorEvent::HumanPreempt {
                                    reason: "Physical keypress detected".into(),
                                    at_ms,
                                });
                            }
                            if (bits & BIT_PREEMPT_MOUSE) != 0 {
                                let _ = tx.try_send(SafetyMonitorEvent::HumanPreempt {
                                    reason: "Physical mouse movement detected".into(),
                                    at_ms,
                                });
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            });
    }

    pub fn run_loop(
        flags: Arc<SafetyFlags>,
        tx: mpsc::Sender<SafetyMonitorEvent>,
        relay_stop: Arc<AtomicBool>,
        id_tx: std::sync::mpsc::Sender<Result<u32, String>>,
    ) {
        let _ = HOOK_STATE.set(HookState {
            flags,
            has_last_pos: AtomicBool::new(false),
            last_x: AtomicI32::new(0),
            last_y: AtomicI32::new(0),
            pending_bits: AtomicU8::new(0),
            pending_ms: AtomicU64::new(0),
        });

        spawn_relay_thread(tx, relay_stop);

        let tid = unsafe { GetCurrentThreadId() };
        let hmod = unsafe { GetModuleHandleW(None) }.unwrap_or_default();

        let kb_hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hmod, 0) };
        let ms_hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hmod, 0) };

        match (kb_hook, ms_hook) {
            (Ok(kh), Ok(mh)) => {
                let _ = id_tx.send(Ok(tid));
                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                unsafe {
                    let _ = UnhookWindowsHookEx(kh);
                    let _ = UnhookWindowsHookEx(mh);
                }
            }
            (kb, ms) => {
                if let Ok(kh) = kb {
                    unsafe {
                        let _ = UnhookWindowsHookEx(kh);
                    }
                }
                if let Ok(mh) = ms {
                    unsafe {
                        let _ = UnhookWindowsHookEx(mh);
                    }
                }
                let _ = id_tx.send(Err(
                    "SetWindowsHookExW failed to install low-level hooks".into()
                ));
            }
        }
    }

    pub fn stop_loop(thread_id: u32) {
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}
