pub mod clipboard;
pub mod hotkey;
pub mod injector;
pub mod macos;
pub mod windows;

pub use clipboard::{ClipboardBackend, ClipboardItem, ClipboardSnapshot, PasteReceipt};
pub use hotkey::GlobalHotkeyListener;
pub use injector::{InjectionGateCheck, PlatformSecurityProbe, TransactionTextInjector};

use voice_core::{CoreError, PermissionSnapshot};

/// Center point of the currently focused OS window for multi-monitor overlay placement.
#[derive(Debug, Clone, Copy)]
pub enum ActivePoint {
    /// Quartz / Cocoa logical display points (macOS top-left origin, Y-down).
    Logical(f64, f64),
    /// Physical screen pixels (Windows top-left origin, Y-down).
    Physical(f64, f64),
}

/// Returns the center point of the currently focused application window across all monitors.
pub fn focused_window_center() -> Option<ActivePoint> {
    #[cfg(target_os = "macos")]
    {
        macos::focused_window_center()
    }
    #[cfg(target_os = "windows")]
    {
        windows::focused_window_center()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// Configures an OS window handle as a non-activating cross-Space floating overlay.
pub fn configure_non_activating_overlay(native_window: *mut std::ffi::c_void) {
    #[cfg(target_os = "macos")]
    {
        macos::configure_non_activating_overlay(native_window);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = native_window;
    }
}

/// Orders an overlay window to the front without activating the app or stealing keyboard focus.
pub fn show_overlay_non_activating(native_window: *mut std::ffi::c_void) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::show_overlay_non_activating(native_window);
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = native_window;
        false
    }
}

/// Orders an overlay window out without disturbing active keyboard focus on any monitor.
pub fn hide_overlay_non_activating(native_window: *mut std::ffi::c_void) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::hide_overlay_non_activating(native_window);
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = native_window;
        false
    }
}

/// Returns current OS permission readiness for onboarding & diagnostics.
pub fn inspect_permissions() -> PermissionSnapshot {
    #[cfg(target_os = "macos")]
    {
        macos::inspect_permissions()
    }
    #[cfg(target_os = "windows")]
    {
        windows::inspect_permissions()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        PermissionSnapshot {
            microphone: voice_core::PermissionState::NotDetermined,
            accessibility: voice_core::PermissionState::NotRequired,
            input_monitoring: voice_core::PermissionState::NotRequired,
            platform: std::env::consts::OS.to_string(),
        }
    }
}

/// Opens the native OS system preferences pane for the requested permission kind.
pub fn open_permission_settings(kind: &str) -> Result<(), CoreError> {
    #[cfg(target_os = "macos")]
    {
        macos::open_permission_settings(kind)
    }
    #[cfg(target_os = "windows")]
    {
        windows::open_permission_settings(kind)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = kind;
        Ok(())
    }
}
