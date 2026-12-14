use std::time::Duration;

use voice_core::ports::ForegroundProbe;
#[cfg(target_os = "windows")]
use voice_core::FallbackReason;
use voice_core::{CoreError, ForegroundTarget, PermissionSnapshot, PermissionState};

use crate::clipboard::{ClipboardBackend, ClipboardSnapshot, PasteReceipt};
use crate::hotkey::{GlobalHotkeyListener, HotkeyCallback};
use crate::injector::{InjectionGateCheck, PlatformSecurityProbe};
use crate::ActivePoint;

/// Windows native implementation checklist:
/// - Hotkey: `SetWindowsHookExW(WH_KEYBOARD_LL)` on dedicated message loop thread
/// - Foreground: `GetAncestor(GetForegroundWindow(), GA_ROOT)` + `QueryFullProcessImageNameW`
/// - Security Gate: Token Integrity Level check for UIPI elevated windows (fallback unless `uiAccess="true"`)
/// - Clipboard: `OpenClipboard` (5x 10ms retry) + `ExcludeClipboardContentFromMonitorProcessing`
///   + `SetClipboardData(CF_UNICODETEXT, NULL)` delayed rendering via `WM_RENDERFORMAT`
/// - Keystroke: `SendInput` with `MapVirtualKeyW` hardware scan codes
pub struct WindowsPlatform;

#[cfg(target_os = "windows")]
mod win_focus {
    use std::ffi::c_void;

    type HWND = *mut c_void;

    #[repr(C)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct GUITHREADINFO {
        cb_size: u32,
        flags: u32,
        hwnd_active: HWND,
        hwnd_focus: HWND,
        hwnd_capture: HWND,
        hwnd_menu_owner: HWND,
        hwnd_move_size: HWND,
        hwnd_caret: HWND,
        rc_caret: RECT,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> HWND;
        fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        fn GetGUIThreadInfo(id_thread: u32, lpgui: *mut GUITHREADINFO) -> i32;
        fn GetClassNameW(hwnd: HWND, lp_class_name: *mut u16, n_max_count: i32) -> i32;
        fn GetWindowRect(hwnd: HWND, lp_rect: *mut RECT) -> i32;
    }

    fn class_name(hwnd: HWND) -> String {
        if hwnd.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }

    /// Checks whether the foreground Windows thread has an editable focus target rather than
    /// Desktop / Taskbar / unfocused shell surface.
    pub fn has_focused_input() -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return false;
            }
            let fg_cls = class_name(fg);
            if matches!(
                fg_cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
            let mut pid = 0u32;
            let tid = GetWindowThreadProcessId(fg, &mut pid);
            let empty_info = || GUITHREADINFO {
                cb_size: std::mem::size_of::<GUITHREADINFO>() as u32,
                flags: 0,
                hwnd_active: std::ptr::null_mut(),
                hwnd_focus: std::ptr::null_mut(),
                hwnd_capture: std::ptr::null_mut(),
                hwnd_menu_owner: std::ptr::null_mut(),
                hwnd_move_size: std::ptr::null_mut(),
                hwnd_caret: std::ptr::null_mut(),
                rc_caret: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
            };

            // Try thread-specific info first, then system foreground GUI thread (id_thread = 0)
            // so multi-monitor UWP ApplicationFrameWindow / Electron child threads resolve cleanly.
            let mut info = empty_info();
            let got_info =
                GetGUIThreadInfo(tid, &mut info) != 0 || GetGUIThreadInfo(0, &mut info) != 0;
            if got_info {
                if !info.hwnd_caret.is_null() {
                    return true;
                }
                if info.hwnd_focus.is_null() {
                    // Chromium/Electron/UWP/Terminal frames may omit legacy Win32 hwnd_focus.
                    return matches!(
                        fg_cls.as_str(),
                        "Chrome_WidgetWin_1"
                            | "ApplicationFrameWindow"
                            | "CASCADIA_HOSTING_WINDOW_CLASS"
                            | "ConsoleWindowClass"
                    );
                }
                let focus_cls = class_name(info.hwnd_focus);
                if matches!(focus_cls.as_str(), "SysListView32" | "DirectUIHWND")
                    && matches!(fg_cls.as_str(), "CabinetWClass" | "Progman" | "WorkerW")
                {
                    return false;
                }
            }
            true
        }
    }

    pub fn focused_window_center() -> Option<crate::ActivePoint> {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return None;
            }
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(fg, &mut rect) != 0 && rect.right > rect.left && rect.bottom > rect.top
            {
                Some(crate::ActivePoint::Physical(
                    (rect.left + rect.right) as f64 * 0.5,
                    (rect.top + rect.bottom) as f64 * 0.5,
                ))
            } else {
                None
            }
        }
    }
}

impl ForegroundProbe for WindowsPlatform {
    fn current_target(&self) -> Result<ForegroundTarget, CoreError> {
        Ok(ForegroundTarget {
            app_id: "windows.frontmost.pending".into(),
            app_name: "Frontmost App".into(),
            process_id: 0,
            window_id: 0,
        })
    }
}

impl PlatformSecurityProbe for WindowsPlatform {
    fn check_injection_allowed(&self, _target: &ForegroundTarget) -> InjectionGateCheck {
        #[cfg(target_os = "windows")]
        {
            if !win_focus::has_focused_input() {
                return InjectionGateCheck::Blocked {
                    reason: FallbackReason::NoFocusedInput,
                    detail: Some("当前未聚焦到可输入区域，文字已保留在剪贴板".into()),
                };
            }
        }
        InjectionGateCheck::Allowed
    }
}

impl ClipboardBackend for WindowsPlatform {
    fn snapshot(&self) -> Result<ClipboardSnapshot, CoreError> {
        Ok(ClipboardSnapshot::default())
    }

    fn write_plain_text(&self, _text: &str, _transient: bool) -> Result<(), CoreError> {
        Ok(())
    }

    fn write_delayed_text_and_paste(
        &self,
        _text: &str,
        _receipt_timeout: Duration,
    ) -> Result<PasteReceipt, CoreError> {
        Ok(PasteReceipt {
            consumed_by_target: false,
            waited_ms: 0,
        })
    }

    fn restore(&self, _snapshot: &ClipboardSnapshot) -> Result<(), CoreError> {
        Ok(())
    }
}

impl GlobalHotkeyListener for WindowsPlatform {
    fn start(&self, _binding: &str, _on_edge: HotkeyCallback) -> Result<(), CoreError> {
        Ok(())
    }

    fn update_binding(&self, _binding: &str) -> Result<(), CoreError> {
        Ok(())
    }

    fn stop(&self) -> Result<(), CoreError> {
        Ok(())
    }
}

pub fn inspect_permissions() -> PermissionSnapshot {
    PermissionSnapshot {
        microphone: PermissionState::NotDetermined,
        accessibility: PermissionState::NotRequired,
        input_monitoring: PermissionState::NotRequired,
        platform: "windows".into(),
    }
}

pub fn open_permission_settings(_kind: &str) -> Result<(), CoreError> {
    // TODO(Phase 1-Win): Launch `ms-settings:privacy-microphone`.
    Ok(())
}

pub fn focused_window_center() -> Option<ActivePoint> {
    #[cfg(target_os = "windows")]
    {
        win_focus::focused_window_center()
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}
