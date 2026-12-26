//! Native OS input injector that verifies `SafetyFlags` immediately before
//! EVERY mouse/keyboard syscall (Invariant 6).

use crate::safety_flags::SafetyFlags;
use crate::InputError;
use pilotzero_core::{
    CoordinateMapper, HotkeyModifier, MouseButton, NormalizedPoint, ScrollDirection,
};
use std::sync::Arc;

/// Thread-safe interface for executing low-level mouse and keyboard actions.
pub trait InputInjector: Send + Sync {
    fn move_cursor(
        &self,
        point: NormalizedPoint,
        mapper: &CoordinateMapper,
        flags: &SafetyFlags,
    ) -> Result<(), InputError>;

    fn click(
        &self,
        point: NormalizedPoint,
        button: MouseButton,
        mapper: &CoordinateMapper,
        flags: &SafetyFlags,
    ) -> Result<(), InputError>;

    fn double_click(
        &self,
        point: NormalizedPoint,
        mapper: &CoordinateMapper,
        flags: &SafetyFlags,
    ) -> Result<(), InputError>;

    fn drag(
        &self,
        from: NormalizedPoint,
        to: NormalizedPoint,
        mapper: &CoordinateMapper,
        flags: &SafetyFlags,
    ) -> Result<(), InputError>;

    fn scroll(
        &self,
        point: NormalizedPoint,
        direction: ScrollDirection,
        amount: i32,
        mapper: &CoordinateMapper,
        flags: &SafetyFlags,
    ) -> Result<(), InputError>;

    fn type_text(
        &self,
        text: &str,
        press_enter: bool,
        flags: &SafetyFlags,
    ) -> Result<(), InputError>;

    fn press_hotkey(
        &self,
        modifiers: &[HotkeyModifier],
        key: &str,
        flags: &SafetyFlags,
    ) -> Result<(), InputError>;
}

pub fn default_input_injector() -> Arc<dyn InputInjector> {
    platform::create_injector()
}

#[cfg(target_os = "windows")]
mod platform {
    use super::InputInjector;
    use crate::safety_flags::SafetyFlags;
    use crate::InputError;
    use pilotzero_core::{
        CoordinateMapper, HotkeyModifier, MouseButton, NormalizedPoint, ScrollDirection,
    };
    use std::mem::size_of;
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
        MOUSEINPUT, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
        VK_F1, VK_F10, VK_F11, VK_F12, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9,
        VK_HOME, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT,
        VK_SPACE, VK_TAB, VK_UP,
    };

    pub struct WindowsInputInjector;

    fn send_checked(inputs: &[INPUT], flags: &SafetyFlags) -> Result<(), InputError> {
        flags.check_can_inject()?;
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(InputError::Platform(format!(
                "SendInput sent {sent} of {} events",
                inputs.len()
            )));
        }
        Ok(())
    }

    fn mouse_move_input(ax: i32, ay: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: ax,
                    dy: ay,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn mouse_button_input(flag: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: data,
                    dwFlags: flag,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn vk_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if key_up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn unicode_input(code_unit: u16, key_up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: code_unit,
                    dwFlags: if key_up {
                        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                    } else {
                        KEYEVENTF_UNICODE
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn map_key(key: &str) -> Result<VIRTUAL_KEY, InputError> {
        let lower = key.trim().to_ascii_lowercase();
        let vk = match lower.as_str() {
            "enter" | "return" => VK_RETURN,
            "esc" | "escape" => VK_ESCAPE,
            "tab" => VK_TAB,
            "space" => VK_SPACE,
            "backspace" | "bksp" => VK_BACK,
            "delete" | "del" => VK_DELETE,
            "home" => VK_HOME,
            "end" => VK_END,
            "pageup" | "pgup" => VK_PRIOR,
            "pagedown" | "pgdn" => VK_NEXT,
            "up" | "arrowup" => VK_UP,
            "down" | "arrowdown" => VK_DOWN,
            "left" | "arrowleft" => VK_LEFT,
            "right" | "arrowright" => VK_RIGHT,
            "f1" => VK_F1,
            "f2" => VK_F2,
            "f3" => VK_F3,
            "f4" => VK_F4,
            "f5" => VK_F5,
            "f6" => VK_F6,
            "f7" => VK_F7,
            "f8" => VK_F8,
            "f9" => VK_F9,
            "f10" => VK_F10,
            "f11" => VK_F11,
            "f12" => VK_F12,
            s if s.len() == 1 => {
                let ch = s.as_bytes()[0].to_ascii_uppercase();
                if ch.is_ascii_alphanumeric() {
                    VIRTUAL_KEY(ch as u16)
                } else {
                    return Err(InputError::UnsupportedHotkey(key.into()));
                }
            }
            _ => return Err(InputError::UnsupportedHotkey(key.into())),
        };
        Ok(vk)
    }

    impl InputInjector for WindowsInputInjector {
        fn move_cursor(
            &self,
            point: NormalizedPoint,
            mapper: &CoordinateMapper,
            flags: &SafetyFlags,
        ) -> Result<(), InputError> {
            let phys = mapper.to_physical(point);
            let (ax, ay) = mapper.to_win32_virtual_absolute(phys);
            send_checked(&[mouse_move_input(ax, ay)], flags)
        }

        fn click(
            &self,
            point: NormalizedPoint,
            button: MouseButton,
            mapper: &CoordinateMapper,
            flags: &SafetyFlags,
        ) -> Result<(), InputError> {
            self.move_cursor(point, mapper, flags)?;
            thread::sleep(Duration::from_millis(12));
            let (down, up) = match button {
                MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
            };
            send_checked(&[mouse_button_input(down, 0)], flags)?;
            thread::sleep(Duration::from_millis(18));
            send_checked(&[mouse_button_input(up, 0)], flags)
        }

        fn double_click(
            &self,
            point: NormalizedPoint,
            mapper: &CoordinateMapper,
            flags: &SafetyFlags,
        ) -> Result<(), InputError> {
            self.click(point, MouseButton::Left, mapper, flags)?;
            thread::sleep(Duration::from_millis(45));
            self.click(point, MouseButton::Left, mapper, flags)
        }

        fn drag(
            &self,
            from: NormalizedPoint,
            to: NormalizedPoint,
            mapper: &CoordinateMapper,
            flags: &SafetyFlags,
        ) -> Result<(), InputError> {
            self.move_cursor(from, mapper, flags)?;
            thread::sleep(Duration::from_millis(15));
            send_checked(&[mouse_button_input(MOUSEEVENTF_LEFTDOWN, 0)], flags)?;
            let steps = 10;
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                let ix = from.x as f64 + (to.x as f64 - from.x as f64) * t;
                let iy = from.y as f64 + (to.y as f64 - from.y as f64) * t;
                let pt = NormalizedPoint::clamped(ix.round() as i32, iy.round() as i32);
                self.move_cursor(pt, mapper, flags)?;
                thread::sleep(Duration::from_millis(8));
            }
            send_checked(&[mouse_button_input(MOUSEEVENTF_LEFTUP, 0)], flags)
        }

        fn scroll(
            &self,
            point: NormalizedPoint,
            direction: ScrollDirection,
            amount: i32,
            mapper: &CoordinateMapper,
            flags: &SafetyFlags,
        ) -> Result<(), InputError> {
            self.move_cursor(point, mapper, flags)?;
            let delta = amount.clamp(1, 20) * 120;
            let (flag, raw_delta) = match direction {
                ScrollDirection::Up => (MOUSEEVENTF_WHEEL, delta),
                ScrollDirection::Down => (MOUSEEVENTF_WHEEL, -delta),
                ScrollDirection::Right => (MOUSEEVENTF_HWHEEL, delta),
                ScrollDirection::Left => (MOUSEEVENTF_HWHEEL, -delta),
            };
            send_checked(&[mouse_button_input(flag, raw_delta as u32)], flags)
        }

        fn type_text(
            &self,
            text: &str,
            press_enter: bool,
            flags: &SafetyFlags,
        ) -> Result<(), InputError> {
            for code in text.encode_utf16() {
                if code == b'\n' as u16 {
                    send_checked(&[vk_input(VK_RETURN, false), vk_input(VK_RETURN, true)], flags)?;
                } else {
                    send_checked(&[unicode_input(code, false), unicode_input(code, true)], flags)?;
                }
            }
            if press_enter {
                send_checked(&[vk_input(VK_RETURN, false), vk_input(VK_RETURN, true)], flags)?;
            }
            Ok(())
        }

        fn press_hotkey(
            &self,
            modifiers: &[HotkeyModifier],
            key: &str,
            flags: &SafetyFlags,
        ) -> Result<(), InputError> {
            let main_vk = map_key(key)?;
            let mod_vks: Vec<VIRTUAL_KEY> = modifiers
                .iter()
                .map(|m| match m {
                    HotkeyModifier::Ctrl => VK_CONTROL,
                    HotkeyModifier::Alt => VK_MENU,
                    HotkeyModifier::Shift => VK_SHIFT,
                    HotkeyModifier::Meta => VK_LWIN,
                })
                .collect();

            let mut seq = Vec::with_capacity(mod_vks.len() * 2 + 2);
            for &mv in &mod_vks {
                seq.push(vk_input(mv, false));
            }
            seq.push(vk_input(main_vk, false));
            seq.push(vk_input(main_vk, true));
            for &mv in mod_vks.iter().rev() {
                seq.push(vk_input(mv, true));
            }
            send_checked(&seq, flags)
        }
    }

    pub fn create_injector() -> Arc<dyn InputInjector> {
        Arc::new(WindowsInputInjector)
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::InputInjector;
    use crate::safety_flags::SafetyFlags;
    use crate::InputError;
    use pilotzero_core::{
        CoordinateMapper, HotkeyModifier, MouseButton, NormalizedPoint, ScrollDirection,
    };
    use std::sync::Arc;

    pub struct UnixInputInjector;

    impl InputInjector for UnixInputInjector {
        fn move_cursor(&self, _p: NormalizedPoint, _m: &CoordinateMapper, f: &SafetyFlags) -> Result<(), InputError> {
            f.check_can_inject()?;
            Err(InputError::Platform("native macOS/Linux CGEvent/XTest backend requires platform build".into()))
        }
        fn click(&self, _p: NormalizedPoint, _b: MouseButton, _m: &CoordinateMapper, f: &SafetyFlags) -> Result<(), InputError> {
            f.check_can_inject()?;
            Err(InputError::Platform("native macOS/Linux CGEvent/XTest backend requires platform build".into()))
        }
        fn double_click(&self, _p: NormalizedPoint, _m: &CoordinateMapper, f: &SafetyFlags) -> Result<(), InputError> {
            f.check_can_inject()?;
            Err(InputError::Platform("native macOS/Linux CGEvent/XTest backend requires platform build".into()))
        }
        fn drag(&self, _a: NormalizedPoint, _b: NormalizedPoint, _m: &CoordinateMapper, f: &SafetyFlags) -> Result<(), InputError> {
            f.check_can_inject()?;
            Err(InputError::Platform("native macOS/Linux CGEvent/XTest backend requires platform build".into()))
        }
        fn scroll(&self, _p: NormalizedPoint, _d: ScrollDirection, _a: i32, _m: &CoordinateMapper, f: &SafetyFlags) -> Result<(), InputError> {
            f.check_can_inject()?;
            Err(InputError::Platform("native macOS/Linux CGEvent/XTest backend requires platform build".into()))
        }
        fn type_text(&self, _t: &str, _e: bool, f: &SafetyFlags) -> Result<(), InputError> {
            f.check_can_inject()?;
            Err(InputError::Platform("native macOS/Linux CGEvent/XTest backend requires platform build".into()))
        }
        fn press_hotkey(&self, _mo: &[HotkeyModifier], _k: &str, f: &SafetyFlags) -> Result<(), InputError> {
            f.check_can_inject()?;
            Err(InputError::Platform("native macOS/Linux CGEvent/XTest backend requires platform build".into()))
        }
    }

    pub fn create_injector() -> Arc<dyn InputInjector> {
        Arc::new(UnixInputInjector)
    }
}
