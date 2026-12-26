//! Platform-native Accessibility Tree backends.
//! On Windows, UIAutomation runs on a single dedicated MTA OS thread (`pilotzero-uia-mta`)
//! initialized once with `CoInitializeEx(COINIT_MULTITHREADED)`, serving bounded channel requests.

use crate::A11yBackend;

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::A11yBackend;
    use crate::{now_unix_ms, A11yError, ExtractOptions};
    use pilotzero_core::{A11yNode, A11yTree, CoordinateMapper, PhysicalRect};
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::mpsc::{self, SyncSender};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::core::{Interface, BSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
        IUIAutomationTreeWalker, IUIAutomationValuePattern, UIA_ButtonControlTypeId,
        UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_CONTROLTYPE_ID,
        UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_HyperlinkControlTypeId,
        UIA_InvokePatternId, UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId,
        UIA_RadioButtonControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
        UIA_TreeItemControlTypeId, UIA_ValuePatternId,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    };

    const UIA_QUEUE_CAPACITY: usize = 8;

    enum UiaCommand {
        Extract {
            mapper: CoordinateMapper,
            options: ExtractOptions,
            reply: SyncSender<Result<A11yTree, A11yError>>,
        },
        Invoke {
            node: A11yNode,
            mapper: CoordinateMapper,
            reply: SyncSender<Result<(), A11yError>>,
        },
        SetValue {
            node: A11yNode,
            value: String,
            mapper: CoordinateMapper,
            reply: SyncSender<Result<(), A11yError>>,
        },
        Shutdown,
    }

    pub struct WindowsUiaBackend {
        tx: SyncSender<UiaCommand>,
        worker: Option<JoinHandle<()>>,
    }

    impl WindowsUiaBackend {
        pub fn new() -> Result<Self, A11yError> {
            let (tx, rx) = mpsc::sync_channel::<UiaCommand>(UIA_QUEUE_CAPACITY);
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), A11yError>>(1);

            let worker = std::thread::Builder::new()
                .name("pilotzero-uia-mta".into())
                .spawn(move || uia_mta_thread(rx, ready_tx))
                .map_err(|e| A11yError::Platform(format!("failed to spawn UIA MTA thread: {e}")))?;

            ready_rx
                .recv_timeout(Duration::from_secs(5))
                .map_err(|e| A11yError::Platform(format!("UIA MTA thread init timeout: {e}")))??;

            Ok(Self {
                tx,
                worker: Some(worker),
            })
        }
    }

    impl Drop for WindowsUiaBackend {
        fn drop(&mut self) {
            let _ = self.tx.try_send(UiaCommand::Shutdown);
            if let Some(handle) = self.worker.take() {
                let _ = handle.join();
            }
        }
    }

    fn uia_mta_thread(
        rx: mpsc::Receiver<UiaCommand>,
        ready_tx: SyncSender<Result<(), A11yError>>,
    ) {
        // Ensure Per-Monitor V2 DPI awareness so UIA bounding rects match physical DXGI pixels.
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        // Initialize COM strictly once on this dedicated MTA thread.
        let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let should_uninit = com_hr.is_ok();

        let automation: IUIAutomation =
            match unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
                Ok(a) => a,
                Err(e) => {
                    let _ = ready_tx.send(Err(A11yError::Platform(format!(
                        "CoCreateInstance(CUIAutomation): {e}"
                    ))));
                    if should_uninit {
                        unsafe { CoUninitialize() };
                    }
                    return;
                }
            };

        let walker: IUIAutomationTreeWalker = match unsafe { automation.ControlViewWalker() } {
            Ok(w) => w,
            Err(e) => {
                let _ = ready_tx.send(Err(A11yError::Platform(format!(
                    "ControlViewWalker: {e}"
                ))));
                if should_uninit {
                    unsafe { CoUninitialize() };
                }
                return;
            }
        };

        let _ = ready_tx.send(Ok(()));

        while let Ok(cmd) = rx.recv() {
            match cmd {
                UiaCommand::Extract {
                    mapper,
                    options,
                    reply,
                } => {
                    let res = extract_foreground_tree_on_mta(
                        &automation,
                        &walker,
                        &mapper,
                        options,
                    );
                    let _ = reply.send(res);
                }
                UiaCommand::Invoke {
                    node,
                    mapper,
                    reply,
                } => {
                    let res = invoke_node_on_mta(&automation, &walker, &node, &mapper);
                    let _ = reply.send(res);
                }
                UiaCommand::SetValue {
                    node,
                    value,
                    mapper,
                    reply,
                } => {
                    let res = set_node_value_on_mta(&automation, &walker, &node, &value, &mapper);
                    let _ = reply.send(res);
                }
                UiaCommand::Shutdown => break,
            }
        }

        drop(walker);
        drop(automation);
        if should_uninit {
            unsafe { CoUninitialize() };
        }
    }

    fn get_window_title(hwnd: HWND) -> String {
        let mut buf = [0u16; 512];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if len > 0 {
            OsString::from_wide(&buf[..len as usize])
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        }
    }

    fn get_process_name(hwnd: HWND) -> String {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 {
            return String::new();
        }
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
        };
        unsafe {
            let _ = CloseHandle(handle);
        }
        if ok.is_ok() && size > 0 {
            let full = OsString::from_wide(&buf[..size as usize])
                .to_string_lossy()
                .into_owned();
            std::path::Path::new(&full)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(full)
        } else {
            String::new()
        }
    }

    fn role_name(ct: UIA_CONTROLTYPE_ID) -> &'static str {
        if ct == UIA_ButtonControlTypeId {
            "button"
        } else if ct == UIA_EditControlTypeId {
            "edit"
        } else if ct == UIA_HyperlinkControlTypeId {
            "hyperlink"
        } else if ct == UIA_MenuItemControlTypeId {
            "menuitem"
        } else if ct == UIA_TabItemControlTypeId {
            "tabitem"
        } else if ct == UIA_CheckBoxControlTypeId {
            "checkbox"
        } else if ct == UIA_RadioButtonControlTypeId {
            "radiobutton"
        } else if ct == UIA_ComboBoxControlTypeId {
            "combobox"
        } else if ct == UIA_DocumentControlTypeId {
            "document"
        } else if ct == UIA_ListItemControlTypeId {
            "listitem"
        } else if ct == UIA_TreeItemControlTypeId {
            "treeitem"
        } else if ct == UIA_TextControlTypeId {
            "text"
        } else {
            "element"
        }
    }

    fn find_matching_element(
        automation: &IUIAutomation,
        walker: &IUIAutomationTreeWalker,
        target: &A11yNode,
        mapper: &CoordinateMapper,
    ) -> Result<IUIAutomationElement, A11yError> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            return Err(A11yError::NoForegroundWindow);
        }
        let root = unsafe { automation.ElementFromHandle(hwnd) }
            .map_err(|e| A11yError::Platform(format!("ElementFromHandle: {e}")))?;

        let deadline = Instant::now() + Duration::from_millis(80);
        let mut queue: VecDeque<(IUIAutomationElement, usize)> = VecDeque::new();
        queue.push_back((root, 0));
        let mut visited = 0usize;

        while let Some((elem, depth)) = queue.pop_front() {
            if visited >= 400 || Instant::now() > deadline {
                break;
            }
            visited += 1;

            let name = unsafe { elem.CurrentName() }
                .map(|b| b.to_string())
                .unwrap_or_default();
            let aid = unsafe { elem.CurrentAutomationId() }
                .map(|b| b.to_string())
                .unwrap_or_default();
            let role = unsafe { elem.CurrentControlType() }
                .map(role_name)
                .unwrap_or("element");
            let rect = unsafe { elem.CurrentBoundingRectangle() }.ok();

            let aid_match = !target.automation_id.is_empty() && aid == target.automation_id;
            let name_match = !target.name.is_empty() && name == target.name && role == target.role;

            if aid_match || name_match {
                if let Some(r) = rect {
                    let norm = mapper.rect_to_normalized(PhysicalRect {
                        x: r.left,
                        y: r.top,
                        width: r.right - r.left,
                        height: r.bottom - r.top,
                    });
                    let dx = (norm.center().x as i32 - target.bounds.center().x as i32).abs();
                    let dy = (norm.center().y as i32 - target.bounds.center().y as i32).abs();
                    if aid_match || (dx <= 40 && dy <= 40) {
                        return Ok(elem);
                    }
                } else if aid_match {
                    return Ok(elem);
                }
            }

            if depth < 12 {
                if let Ok(mut child) = unsafe { walker.GetFirstChildElement(&elem) } {
                    loop {
                        queue.push_back((child.clone(), depth + 1));
                        match unsafe { walker.GetNextSiblingElement(&child) } {
                            Ok(next) => child = next,
                            Err(_) => break,
                        }
                    }
                }
            }
        }

        Err(A11yError::ElementNotFound(target.name.clone()))
    }

    fn extract_foreground_tree_on_mta(
        automation: &IUIAutomation,
        walker: &IUIAutomationTreeWalker,
        mapper: &CoordinateMapper,
        options: ExtractOptions,
    ) -> Result<A11yTree, A11yError> {
        let started = Instant::now();
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            return Err(A11yError::NoForegroundWindow);
        }
        let title = get_window_title(hwnd);
        let process_name = get_process_name(hwnd);

        let mut wr = windows::Win32::Foundation::RECT::default();
        let win_bounds = if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
            mapper.rect_to_normalized(PhysicalRect {
                x: wr.left,
                y: wr.top,
                width: (wr.right - wr.left).max(0),
                height: (wr.bottom - wr.top).max(0),
            })
        } else {
            mapper.rect_to_normalized(mapper.reference_bounds())
        };

        let root = unsafe { automation.ElementFromHandle(hwnd) }
            .map_err(|e| A11yError::Platform(format!("ElementFromHandle: {e}")))?;

        let deadline = started + Duration::from_millis(options.timeout_ms.max(10));
        let mut nodes = Vec::with_capacity(options.max_nodes.min(256));
        let mut queue: VecDeque<(IUIAutomationElement, Option<u32>, usize)> = VecDeque::new();
        queue.push_back((root, None, 0));

        let mut next_id = 1u32;
        while let Some((elem, parent_id, depth)) = queue.pop_front() {
            if nodes.len() >= options.max_nodes || Instant::now() > deadline {
                break;
            }

            let name = unsafe { elem.CurrentName() }
                .map(|b| b.to_string())
                .unwrap_or_default();
            let automation_id = unsafe { elem.CurrentAutomationId() }
                .map(|b| b.to_string())
                .unwrap_or_default();
            let ct = unsafe { elem.CurrentControlType() }.unwrap_or(UIA_CONTROLTYPE_ID(0));
            let role = role_name(ct).to_string();
            let r = unsafe { elem.CurrentBoundingRectangle() }.unwrap_or_default();
            let width = (r.right - r.left).max(0);
            let height = (r.bottom - r.top).max(0);
            let bounds = mapper.rect_to_normalized(PhysicalRect {
                x: r.left,
                y: r.top,
                width,
                height,
            });
            let is_enabled = unsafe { elem.CurrentIsEnabled() }
                .map(|b| b.as_bool())
                .unwrap_or(true);
            let is_focused = unsafe { elem.CurrentHasKeyboardFocus() }
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let is_password = unsafe { elem.CurrentIsPassword() }
                .map(|b| b.as_bool())
                .unwrap_or(false);

            let can_invoke = unsafe { elem.GetCurrentPattern(UIA_InvokePatternId) }.is_ok();
            let value_pat = unsafe { elem.GetCurrentPattern(UIA_ValuePatternId) }.ok();
            let can_set_value = value_pat.is_some();

            let value = if is_password {
                None
            } else {
                value_pat.and_then(|p| {
                    p.cast::<IUIAutomationValuePattern>()
                        .ok()
                        .and_then(|vp| unsafe { vp.CurrentValue() }.ok())
                        .map(|b| b.to_string())
                })
            };

            let id = next_id;
            next_id += 1;

            let keep_node = !bounds.is_empty()
                && (!name.trim().is_empty()
                    || !automation_id.trim().is_empty()
                    || is_focused
                    || is_password
                    || can_invoke
                    || can_set_value);

            let recorded_id = if keep_node {
                nodes.push(A11yNode {
                    id,
                    parent_id,
                    role,
                    name,
                    automation_id,
                    value,
                    bounds,
                    is_enabled,
                    is_focused,
                    is_password,
                    can_invoke,
                    can_set_value,
                });
                Some(id)
            } else {
                parent_id
            };

            if depth < options.max_depth {
                if let Ok(mut child) = unsafe { walker.GetFirstChildElement(&elem) } {
                    loop {
                        queue.push_back((child.clone(), recorded_id, depth + 1));
                        if queue.len() + nodes.len() >= options.max_nodes * 3 {
                            break;
                        }
                        match unsafe { walker.GetNextSiblingElement(&child) } {
                            Ok(next) => child = next,
                            Err(_) => break,
                        }
                    }
                }
            }
        }

        Ok(A11yTree {
            window_title: title,
            process_name,
            window_bounds: win_bounds,
            nodes,
            captured_at_ms: now_unix_ms(),
            extraction_time_us: started.elapsed().as_micros() as u64,
        })
    }

    fn invoke_node_on_mta(
        automation: &IUIAutomation,
        walker: &IUIAutomationTreeWalker,
        node: &A11yNode,
        mapper: &CoordinateMapper,
    ) -> Result<(), A11yError> {
        let elem = find_matching_element(automation, walker, node, mapper)?;
        let unk = unsafe { elem.GetCurrentPattern(UIA_InvokePatternId) }
            .map_err(|e| A11yError::UnsupportedPattern(format!("InvokePattern: {e}")))?;
        let pat: IUIAutomationInvokePattern = unk
            .cast()
            .map_err(|e| A11yError::UnsupportedPattern(format!("InvokePattern cast: {e}")))?;
        unsafe { pat.Invoke() }.map_err(|e| A11yError::Platform(format!("Invoke failed: {e}")))
    }

    fn set_node_value_on_mta(
        automation: &IUIAutomation,
        walker: &IUIAutomationTreeWalker,
        node: &A11yNode,
        value: &str,
        mapper: &CoordinateMapper,
    ) -> Result<(), A11yError> {
        let elem = find_matching_element(automation, walker, node, mapper)?;
        let unk = unsafe { elem.GetCurrentPattern(UIA_ValuePatternId) }
            .map_err(|e| A11yError::UnsupportedPattern(format!("ValuePattern: {e}")))?;
        let pat: IUIAutomationValuePattern = unk
            .cast()
            .map_err(|e| A11yError::UnsupportedPattern(format!("ValuePattern cast: {e}")))?;
        let bstr = BSTR::from(value);
        unsafe { pat.SetValue(&bstr) }
            .map_err(|e| A11yError::Platform(format!("SetValue failed: {e}")))
    }

    impl A11yBackend for WindowsUiaBackend {
        fn extract_foreground_tree(
            &self,
            mapper: &CoordinateMapper,
            options: ExtractOptions,
        ) -> Result<A11yTree, A11yError> {
            let (reply, rx) = mpsc::sync_channel(1);
            self.tx
                .try_send(UiaCommand::Extract {
                    mapper: mapper.clone(),
                    options,
                    reply,
                })
                .map_err(|e| A11yError::Platform(format!("UIA queue saturated or closed: {e}")))?;
            rx.recv_timeout(Duration::from_millis(options.timeout_ms.saturating_add(500)))
                .map_err(|e| A11yError::Platform(format!("UIA extract timeout: {e}")))?
        }

        fn invoke_node(&self, node: &A11yNode, mapper: &CoordinateMapper) -> Result<(), A11yError> {
            let (reply, rx) = mpsc::sync_channel(1);
            self.tx
                .try_send(UiaCommand::Invoke {
                    node: node.clone(),
                    mapper: mapper.clone(),
                    reply,
                })
                .map_err(|e| A11yError::Platform(format!("UIA queue saturated or closed: {e}")))?;
            rx.recv_timeout(Duration::from_millis(800))
                .map_err(|e| A11yError::Platform(format!("UIA invoke timeout: {e}")))?
        }

        fn set_node_value(
            &self,
            node: &A11yNode,
            value: &str,
            mapper: &CoordinateMapper,
        ) -> Result<(), A11yError> {
            let (reply, rx) = mpsc::sync_channel(1);
            self.tx
                .try_send(UiaCommand::SetValue {
                    node: node.clone(),
                    value: value.to_string(),
                    mapper: mapper.clone(),
                    reply,
                })
                .map_err(|e| A11yError::Platform(format!("UIA queue saturated or closed: {e}")))?;
            rx.recv_timeout(Duration::from_millis(800))
                .map_err(|e| A11yError::Platform(format!("UIA set_value timeout: {e}")))?
        }
    }

    /// Fallback wrapper if COM/UIA cannot initialize in a restricted session.
    pub struct UnavailableUiaBackend {
        reason: String,
    }

    impl A11yBackend for UnavailableUiaBackend {
        fn extract_foreground_tree(
            &self,
            mapper: &CoordinateMapper,
            _options: ExtractOptions,
        ) -> Result<A11yTree, A11yError> {
            let mut tree = A11yTree::empty("Desktop", "");
            tree.window_bounds = mapper.rect_to_normalized(mapper.reference_bounds());
            tree.captured_at_ms = now_unix_ms();
            Ok(tree)
        }

        fn invoke_node(
            &self,
            _node: &A11yNode,
            _mapper: &CoordinateMapper,
        ) -> Result<(), A11yError> {
            Err(A11yError::Platform(self.reason.clone()))
        }

        fn set_node_value(
            &self,
            _node: &A11yNode,
            _value: &str,
            _mapper: &CoordinateMapper,
        ) -> Result<(), A11yError> {
            Err(A11yError::Platform(self.reason.clone()))
        }
    }

    pub fn create_backend() -> Box<dyn A11yBackend> {
        match WindowsUiaBackend::new() {
            Ok(b) => Box::new(b),
            Err(e) => Box::new(UnavailableUiaBackend {
                reason: e.to_string(),
            }),
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::A11yBackend;
    use crate::{now_unix_ms, A11yError, ExtractOptions};
    use pilotzero_core::{A11yNode, A11yTree, CoordinateMapper};

    pub struct MacAxBackend;

    impl A11yBackend for MacAxBackend {
        fn extract_foreground_tree(
            &self,
            mapper: &CoordinateMapper,
            _options: ExtractOptions,
        ) -> Result<A11yTree, A11yError> {
            let mut tree = A11yTree::empty("macOS Active Window", "ax");
            tree.window_bounds = mapper.rect_to_normalized(mapper.reference_bounds());
            tree.captured_at_ms = now_unix_ms();
            Ok(tree)
        }

        fn invoke_node(
            &self,
            node: &A11yNode,
            _mapper: &CoordinateMapper,
        ) -> Result<(), A11yError> {
            Err(A11yError::UnsupportedPattern(format!(
                "AXUIElement direct invoke unavailable for '{}'; fallback to visual click",
                node.name
            )))
        }

        fn set_node_value(
            &self,
            node: &A11yNode,
            _value: &str,
            _mapper: &CoordinateMapper,
        ) -> Result<(), A11yError> {
            Err(A11yError::UnsupportedPattern(format!(
                "AXUIElement direct set_value unavailable for '{}'; fallback to typing",
                node.name
            )))
        }
    }

    pub fn create_backend() -> Box<dyn A11yBackend> {
        Box::new(MacAxBackend)
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::A11yBackend;
    use crate::{now_unix_ms, A11yError, ExtractOptions};
    use pilotzero_core::{A11yNode, A11yTree, CoordinateMapper};

    pub struct LinuxAtSpiBackend;

    impl A11yBackend for LinuxAtSpiBackend {
        fn extract_foreground_tree(
            &self,
            mapper: &CoordinateMapper,
            _options: ExtractOptions,
        ) -> Result<A11yTree, A11yError> {
            let mut tree = A11yTree::empty("Linux Active Window", "at-spi2");
            tree.window_bounds = mapper.rect_to_normalized(mapper.reference_bounds());
            tree.captured_at_ms = now_unix_ms();
            Ok(tree)
        }

        fn invoke_node(
            &self,
            node: &A11yNode,
            _mapper: &CoordinateMapper,
        ) -> Result<(), A11yError> {
            Err(A11yError::UnsupportedPattern(format!(
                "AT-SPI2 direct invoke unavailable for '{}'; fallback to visual click",
                node.name
            )))
        }

        fn set_node_value(
            &self,
            node: &A11yNode,
            _value: &str,
            _mapper: &CoordinateMapper,
        ) -> Result<(), A11yError> {
            Err(A11yError::UnsupportedPattern(format!(
                "AT-SPI2 direct set_value unavailable for '{}'; fallback to typing",
                node.name
            )))
        }
    }

    pub fn create_backend() -> Box<dyn A11yBackend> {
        Box::new(LinuxAtSpiBackend)
    }
}

#[cfg(target_os = "linux")]
pub use linux_impl::create_backend;
#[cfg(target_os = "macos")]
pub use macos_impl::create_backend;
#[cfg(target_os = "windows")]
pub use windows_impl::create_backend;
