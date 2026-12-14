use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use voice_core::ports::ForegroundProbe;
use voice_core::{
    CoreError, FallbackReason, ForegroundTarget, HotkeyEdge, HotkeyPurpose, PermissionSnapshot,
    PermissionState,
};

use crate::clipboard::{ClipboardBackend, ClipboardItem, ClipboardSnapshot, PasteReceipt};
use crate::hotkey::{GlobalHotkeyListener, HotkeyCallback};
use crate::injector::{InjectionGateCheck, PlatformSecurityProbe};
use crate::ActivePoint;

pub struct MacOsPlatform {
    hotkey_running: Arc<AtomicBool>,
    target_keycode: Arc<AtomicU16>,
    runloop_ref: Arc<Mutex<usize>>,
}

impl Default for MacOsPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl MacOsPlatform {
    pub fn new() -> Self {
        Self {
            hotkey_running: Arc::new(AtomicBool::new(false)),
            target_keycode: Arc::new(AtomicU16::new(61)), // RightOption default
            runloop_ref: Arc::new(Mutex::new(0)),
        }
    }
}

fn binding_to_macos_keycode(binding: &str) -> u16 {
    match binding.trim().to_lowercase().as_str() {
        "rightoption" | "rightalt" | "roption" => 61,
        "leftoption" | "leftalt" | "loption" => 58,
        "rightcommand" | "rcmd" => 54,
        "leftcommand" | "lcmd" => 55,
        "rightcontrol" | "rctrl" => 62,
        "fn" | "globe" => 63,
        "f8" => 100,
        _ => 61,
    }
}

fn is_modifier_keycode(code: u16) -> bool {
    matches!(code, 54 | 55 | 56 | 58 | 59 | 60 | 61 | 62 | 63)
}

fn modifier_flag_for_keycode(code: u16) -> u64 {
    match code {
        58 | 61 => 1 << 19, // kCGEventFlagMaskAlternate
        54 | 55 => 1 << 20, // kCGEventFlagMaskCommand
        59 | 62 => 1 << 18, // kCGEventFlagMaskControl
        56 | 60 => 1 << 17, // kCGEventFlagMaskShift
        63 => 1 << 23,      // kCGEventFlagMaskSecondaryFn
        _ => 0,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use std::ffi::c_void;
    use std::process::Command;

    use objc2::rc::Retained;
    use block2::RcBlock;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSArray, NSData, NSString};

    type CFMachPortRef = *mut c_void;
    type CFRunLoopSourceRef = *mut c_void;
    type CFRunLoopRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CGEventTapProxy = *mut c_void;
    type CGEventRef = *mut c_void;
    type CGEventSourceRef = *mut c_void;

    const K_CG_SESSION_EVENT_TAP: u32 = 1;
    const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_TAP_OPTION_LISTEN_ONLY: u32 = 1;
    const K_CG_HID_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_SOURCE_STATE_PRIVATE: i32 = -1;

    const K_CG_EVENT_KEY_DOWN: u32 = 10;
    const K_CG_EVENT_KEY_UP: u32 = 11;
    const K_CG_EVENT_FLAGS_CHANGED: u32 = 12;
    const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;
    const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 1 << 20;
    const K_VK_ANSI_V: u16 = 0x09;
    const K_VK_ESCAPE: u16 = 53;

    type CGEventTapCallBack = extern "C" fn(
        proxy: CGEventTapProxy,
        event_type: u32,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        fn AXUIElementCreateSystemWide() -> *mut c_void;
        fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
        fn AXUIElementCopyAttributeValue(
            element: *mut c_void,
            attribute: CFStringRef,
            value: *mut *const c_void,
        ) -> i32;
        fn AXUIElementIsAttributeSettable(
            element: *mut c_void,
            attribute: CFStringRef,
            settable: *mut u8,
        ) -> i32;
        fn AXUIElementSetAttributeValue(
            element: *mut c_void,
            attribute: CFStringRef,
            value: *const c_void,
        ) -> i32;
        fn AXValueGetValue(value: *const c_void, the_type: u32, value_ptr: *mut c_void) -> u8;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    const K_AX_VALUE_TYPE_CGPOINT: u32 = 1;
    const K_AX_VALUE_TYPE_CGSIZE: u32 = 2;

    const K_AX_ERROR_FAILURE: i32 = -25200;
    const K_AX_ERROR_CANNOT_COMPLETE: i32 = -25204;
    const K_AX_ERROR_ATTRIBUTE_UNSUPPORTED: i32 = -25205;
    const K_AX_ERROR_NOT_IMPLEMENTED: i32 = -25208;
    const K_AX_ERROR_API_DISABLED: i32 = -25211;
    const K_AX_ERROR_NO_VALUE: i32 = -25212;

    #[link(name = "AVFoundation", kind = "framework")]
    extern "C" {}

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn IsSecureEventInputEnabled() -> u8;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightListenEventAccess() -> u8;
        fn CGRequestListenEventAccess() -> u8;
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: u64,
            callback: CGEventTapCallBack,
            user_info: *mut c_void,
        ) -> CFMachPortRef;
        fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
        fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
        fn CGEventGetFlags(event: CGEventRef) -> u64;
        fn CGEventCreateKeyboardEvent(
            source: CGEventSourceRef,
            virtual_key: u16,
            key_down: bool,
        ) -> CGEventRef;
        fn CGEventSourceCreate(state_id: i32) -> CGEventSourceRef;
        fn CGEventSetFlags(event: CGEventRef, flags: u64);
        fn CGEventPost(tap: u32, event: CGEventRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFRunLoopCommonModes: CFStringRef;
        static kCFBooleanTrue: *const c_void;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFBooleanGetValue(boolean: *const c_void) -> u8;
        fn CFDictionaryCreate(
            allocator: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *const c_void;
        fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: CFMachPortRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopRun();
        fn CFRunLoopStop(rl: CFRunLoopRef);
        fn CFRelease(cf: *const c_void);
    }

    pub fn is_secure_input_enabled() -> bool {
        unsafe { IsSecureEventInputEnabled() != 0 }
    }

    fn is_terminal_app(app_id: &str) -> bool {
        matches!(
            app_id,
            "com.apple.Terminal"
                | "com.googlecode.iterm2"
                | "dev.warp.Warp-Stable"
                | "org.alacritty"
                | "net.kovidgoyal.kitty"
                | "com.github.wez.wezterm"
                | "com.mitchellh.ghostty"
                | "co.zeit.hyper"
        )
    }

    fn is_shell_non_editable_app(app_id: &str) -> bool {
        matches!(
            app_id,
            "com.apple.dock"
                | "com.apple.controlcenter"
                | "com.apple.notificationcenterui"
                | "com.apple.WindowManager"
                | "com.apple.loginwindow"
                | "com.apple.wallpaper.agent"
        )
    }

    unsafe fn copy_ax_string(elem: *mut c_void, attr_name: &str) -> String {
        let attr = NSString::from_str(attr_name);
        let mut val_ref: *const c_void = std::ptr::null();
        let mut out = String::new();
        if AXUIElementCopyAttributeValue(
            elem,
            (&*attr as *const NSString).cast::<c_void>(),
            &mut val_ref,
        ) == 0
            && !val_ref.is_null()
        {
            if CFGetTypeID(val_ref) == CFStringGetTypeID() {
                out = (*(val_ref as *const NSString)).to_string();
            }
            CFRelease(val_ref);
        }
        out
    }

    unsafe fn is_ax_attr_settable(elem: *mut c_void, attr_name: &str) -> bool {
        let attr = NSString::from_str(attr_name);
        let mut settable: u8 = 0;
        AXUIElementIsAttributeSettable(
            elem,
            (&*attr as *const NSString).cast::<c_void>(),
            &mut settable,
        ) == 0
            && settable != 0
    }

    unsafe fn has_ax_attr(elem: *mut c_void, attr_name: &str) -> bool {
        let attr = NSString::from_str(attr_name);
        let mut val_ref: *const c_void = std::ptr::null();
        if AXUIElementCopyAttributeValue(
            elem,
            (&*attr as *const NSString).cast::<c_void>(),
            &mut val_ref,
        ) == 0
            && !val_ref.is_null()
        {
            CFRelease(val_ref);
            return true;
        }
        false
    }

    unsafe fn is_single_element_editable(elem: *mut c_void) -> (bool, String) {
        let role = copy_ax_string(elem, "AXRole");
        if matches!(
            role.as_str(),
            "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField" | "AXTextEditor"
        ) {
            return (true, role);
        }

        let subrole = copy_ax_string(elem, "AXSubrole");
        if matches!(
            subrole.as_str(),
            "AXSearchField"
                | "AXSecureTextField"
                | "AXTextArea"
                | "AXTextInput"
                | "AXContentEditable"
        ) {
            return (true, role);
        }

        // Covers Electron, Chromium, WebKit/WKWebView, and custom rich editors (Notion/Feishu/Monaco).
        if is_ax_attr_settable(elem, "AXSelectedText")
            || is_ax_attr_settable(elem, "AXSelectedTextRange")
            || has_ax_attr(elem, "AXInsertionPointLineNumber")
        {
            return (true, role);
        }

        if is_ax_attr_settable(elem, "AXValue")
            && !matches!(
                role.as_str(),
                "AXSlider"
                    | "AXCheckBox"
                    | "AXRadioButton"
                    | "AXPopUpButton"
                    | "AXScrollBar"
                    | "AXSplitter"
                    | "AXTabGroup"
                    | "AXDisclosureTriangle"
                    | "AXIncrementor"
                    | "AXProgressIndicator"
            )
        {
            return (true, role);
        }

        let attr_editable = NSString::from_str("AXEditable");
        let mut editable_ref: *const c_void = std::ptr::null();
        if AXUIElementCopyAttributeValue(
            elem,
            (&*attr_editable as *const NSString).cast::<c_void>(),
            &mut editable_ref,
        ) == 0
            && !editable_ref.is_null()
        {
            let is_ed = CFGetTypeID(editable_ref) == CFBooleanGetTypeID()
                && CFBooleanGetValue(editable_ref) != 0;
            CFRelease(editable_ref);
            if is_ed {
                return (true, role);
            }
        }

        (false, role)
    }

    /// Walks up to 2 ancestor levels when focus lands on a leaf text/group node inside a
    /// contenteditable web/Electron container.
    unsafe fn is_element_or_ancestor_editable(elem: *mut c_void) -> (bool, String) {
        let (ok, top_role) = is_single_element_editable(elem);
        if ok {
            return (true, top_role);
        }
        if !matches!(
            top_role.as_str(),
            "AXStaticText" | "AXGroup" | "AXGenericElement" | "AXUnknown" | ""
        ) {
            return (false, top_role);
        }

        let attr_parent = NSString::from_str("AXParent");
        let mut current = elem;
        let mut owned_parents: Vec<*const c_void> = Vec::new();
        let mut matched = false;
        for _ in 0..2 {
            let mut parent_ref: *const c_void = std::ptr::null();
            if AXUIElementCopyAttributeValue(
                current,
                (&*attr_parent as *const NSString).cast::<c_void>(),
                &mut parent_ref,
            ) != 0
                || parent_ref.is_null()
            {
                break;
            }
            owned_parents.push(parent_ref);
            let (p_ok, p_role) = is_single_element_editable(parent_ref as *mut c_void);
            if p_ok {
                matched = true;
                break;
            }
            if matches!(p_role.as_str(), "AXWindow" | "AXApplication") {
                break;
            }
            current = parent_ref as *mut c_void;
        }
        for p in owned_parents {
            CFRelease(p);
        }
        (matched, top_role)
    }

    unsafe fn copy_app_focused_window(app_elem: *mut c_void) -> *const c_void {
        for name in ["AXFocusedWindow", "AXMainWindow"] {
            let attr = NSString::from_str(name);
            let mut win_ref: *const c_void = std::ptr::null();
            if AXUIElementCopyAttributeValue(
                app_elem,
                (&*attr as *const NSString).cast::<c_void>(),
                &mut win_ref,
            ) == 0
                && !win_ref.is_null()
            {
                return win_ref;
            }
        }
        std::ptr::null()
    }

    /// Multi-monitor safe macOS Accessibility focus probe.
    ///
    /// Why 3 tiers: on macOS with external monitors (`Displays have separate Spaces`),
    /// `AXUIElementCreateSystemWide()` frequently returns `NoValue` / `CannotComplete` even
    /// while the active window on the external display has a live text cursor. Querying the
    /// frontmost app's `AXUIElementCreateApplication(pid)` directly (and waking Chromium /
    /// Electron's lazy `AXManualAccessibility` tree when needed) resolves external-monitor
    /// focus reliably.
    pub fn has_focused_editable_input(target: &ForegroundTarget) -> bool {
        let live_target = if target.process_id == 0 || target.app_id == "unknown" {
            current_foreground_target().unwrap_or_else(|_| target.clone())
        } else {
            target.clone()
        };

        if is_shell_non_editable_app(&live_target.app_id) {
            return false;
        }
        if is_terminal_app(&live_target.app_id) {
            return true;
        }

        unsafe {
            if AXIsProcessTrusted() == 0 {
                return true;
            }

            let attr_focused = NSString::from_str("AXFocusedUIElement");
            let attr_focused_ptr = (&*attr_focused as *const NSString).cast::<c_void>();

            let mut focused_ref: *const c_void = std::ptr::null();
            let mut last_err: i32 = K_AX_ERROR_NO_VALUE;
            let mut has_focused_window = false;

            // Tier 1 & Tier 2: Query frontmost application directly (works across external displays/Spaces).
            if live_target.process_id > 0 {
                let app_elem = AXUIElementCreateApplication(live_target.process_id as i32);
                if !app_elem.is_null() {
                    let win_ref = copy_app_focused_window(app_elem);
                    has_focused_window = !win_ref.is_null();

                    last_err =
                        AXUIElementCopyAttributeValue(app_elem, attr_focused_ptr, &mut focused_ref);

                    // Wake lazy Chromium / Electron / WebKit accessibility tree if app accepts it.
                    if (last_err != 0 || focused_ref.is_null()) && has_focused_window {
                        let attr_manual = NSString::from_str("AXManualAccessibility");
                        let set_err = AXUIElementSetAttributeValue(
                            app_elem,
                            (&*attr_manual as *const NSString).cast::<c_void>(),
                            kCFBooleanTrue,
                        );
                        if set_err == 0 {
                            std::thread::sleep(Duration::from_millis(15));
                            last_err = AXUIElementCopyAttributeValue(
                                app_elem,
                                attr_focused_ptr,
                                &mut focused_ref,
                            );
                        }
                    }

                    // Tier 2: Query the focused window itself if app-level query returned nothing.
                    if (last_err != 0 || focused_ref.is_null()) && !win_ref.is_null() {
                        let win_err = AXUIElementCopyAttributeValue(
                            win_ref as *mut c_void,
                            attr_focused_ptr,
                            &mut focused_ref,
                        );
                        if win_err == 0 && !focused_ref.is_null() {
                            last_err = 0;
                        }
                    }

                    if !win_ref.is_null() {
                        CFRelease(win_ref);
                    }
                    CFRelease(app_elem);
                }
            }

            // Tier 3: Fallback to system-wide AX focus (handles XPC sheets, Spotlight, IME panels).
            if focused_ref.is_null() {
                let sys = AXUIElementCreateSystemWide();
                if !sys.is_null() {
                    let sys_err =
                        AXUIElementCopyAttributeValue(sys, attr_focused_ptr, &mut focused_ref);
                    CFRelease(sys);
                    if sys_err == 0 && !focused_ref.is_null() {
                        last_err = 0;
                    } else if last_err == K_AX_ERROR_NO_VALUE {
                        last_err = sys_err;
                    }
                }
            }

            if focused_ref.is_null() {
                // Finder desktop / file browser with no focused text field.
                if live_target.app_id == "com.apple.finder" {
                    return false;
                }
                // No active window on any monitor at all.
                if !has_focused_window {
                    return false;
                }
                // App HAS a focused window (e.g. on an external monitor), but its AX server
                // does not implement or cannot complete AXFocusedUIElement -> fail-open so we
                // never falsely block legitimate external-display / custom-renderer inputs.
                let ax_unavailable = matches!(
                    last_err,
                    K_AX_ERROR_FAILURE
                        | K_AX_ERROR_CANNOT_COMPLETE
                        | K_AX_ERROR_ATTRIBUTE_UNSUPPORTED
                        | K_AX_ERROR_NOT_IMPLEMENTED
                        | K_AX_ERROR_API_DISABLED
                );
                tracing::debug!(
                    app = %live_target.app_id,
                    pid = live_target.process_id,
                    last_err,
                    has_focused_window,
                    allow = ax_unavailable,
                    "macOS AX focus element unavailable"
                );
                return ax_unavailable;
            }

            let (editable, role) = is_element_or_ancestor_editable(focused_ref as *mut c_void);
            CFRelease(focused_ref);
            if !editable {
                tracing::debug!(
                    app = %live_target.app_id,
                    pid = live_target.process_id,
                    role = %role,
                    "macOS AX focused element is not editable"
                );
            }
            editable
        }
    }

    /// Returns the center point (in Quartz logical display coordinates) of the active app's
    /// focused window so the floating overlay appears on whichever monitor the user is typing on.
    pub fn focused_window_center() -> Option<ActivePoint> {
        let target = current_foreground_target().ok()?;
        if target.process_id == 0 {
            return None;
        }
        unsafe {
            if AXIsProcessTrusted() == 0 {
                return None;
            }
            let app_elem = AXUIElementCreateApplication(target.process_id as i32);
            if app_elem.is_null() {
                return None;
            }
            let win_ref = copy_app_focused_window(app_elem);
            CFRelease(app_elem);
            if win_ref.is_null() {
                return None;
            }
            let win_elem = win_ref as *mut c_void;

            let attr_pos = NSString::from_str("AXPosition");
            let attr_size = NSString::from_str("AXSize");
            let mut pos_ref: *const c_void = std::ptr::null();
            let mut size_ref: *const c_void = std::ptr::null();
            let mut pt = CGPoint::default();
            let mut sz = CGSize::default();

            let ok_pos = AXUIElementCopyAttributeValue(
                win_elem,
                (&*attr_pos as *const NSString).cast::<c_void>(),
                &mut pos_ref,
            ) == 0
                && !pos_ref.is_null()
                && AXValueGetValue(
                    pos_ref,
                    K_AX_VALUE_TYPE_CGPOINT,
                    (&mut pt as *mut CGPoint).cast::<c_void>(),
                ) != 0;

            let ok_size = AXUIElementCopyAttributeValue(
                win_elem,
                (&*attr_size as *const NSString).cast::<c_void>(),
                &mut size_ref,
            ) == 0
                && !size_ref.is_null()
                && AXValueGetValue(
                    size_ref,
                    K_AX_VALUE_TYPE_CGSIZE,
                    (&mut sz as *mut CGSize).cast::<c_void>(),
                ) != 0;

            if !pos_ref.is_null() {
                CFRelease(pos_ref);
            }
            if !size_ref.is_null() {
                CFRelease(size_ref);
            }
            CFRelease(win_ref);

            if ok_pos && ok_size && sz.width > 1.0 && sz.height > 1.0 {
                Some(ActivePoint::Logical(
                    pt.x + sz.width * 0.5,
                    pt.y + sz.height * 0.5,
                ))
            } else {
                None
            }
        }
    }

    /// Configures an NSWindow as a cross-Space, cross-monitor non-activating floating overlay.
    pub fn configure_non_activating_overlay(ns_window: *mut c_void) {
        if ns_window.is_null() {
            return;
        }
        unsafe {
            let win = ns_window as *mut AnyObject;
            // CanJoinAllSpaces (1<<0) | Stationary (1<<4) | IgnoresCycle (1<<6) | FullScreenAuxiliary (1<<8)
            let behavior: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
            let level: isize = 25; // NSStatusWindowLevel
            let _: () = msg_send![win, setCollectionBehavior: behavior];
            let _: () = msg_send![win, setLevel: level];
            let _: () = msg_send![win, setHidesOnDeactivate: false];
        }
    }

    /// Shows the overlay NSWindow on any monitor/Space without activating the app or stealing focus.
    pub fn show_overlay_non_activating(ns_window: *mut c_void) {
        if ns_window.is_null() {
            return;
        }
        unsafe {
            let win = ns_window as *mut AnyObject;
            let _: () = msg_send![win, orderFrontRegardless];
        }
    }

    /// Hides the overlay NSWindow without affecting active app focus on any monitor.
    pub fn hide_overlay_non_activating(ns_window: *mut c_void) {
        if ns_window.is_null() {
            return;
        }
        unsafe {
            let win = ns_window as *mut AnyObject;
            let nil: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![win, orderOut: nil];
        }
    }
    pub fn inspect_permissions() -> PermissionSnapshot {
        let accessibility = unsafe {
            if AXIsProcessTrusted() != 0 {
                PermissionState::Granted
            } else {
                PermissionState::Denied
            }
        };
        let input_monitoring = unsafe {
            if CGPreflightListenEventAccess() != 0 {
                PermissionState::Granted
            } else {
                PermissionState::Denied
            }
        };

        let microphone = unsafe {
            let cls = class!(AVCaptureDevice);
            let media_type = NSString::from_str("soun");
            let status: isize = msg_send![cls, authorizationStatusForMediaType: &*media_type];
            match status {
                3 => PermissionState::Granted,
                1 | 2 => PermissionState::Denied,
                _ => PermissionState::NotDetermined,
            }
        };

        PermissionSnapshot {
            microphone,
            accessibility,
            input_monitoring,
            platform: "macos".into(),
        }
    }

    pub fn open_permission_settings(kind: &str) -> Result<(), CoreError> {
        let url = match kind {
            "microphone" => {
                unsafe {
                    let cls = class!(AVCaptureDevice);
                    let media_type = NSString::from_str("soun");
                    let status: isize = msg_send![cls, authorizationStatusForMediaType: &*media_type];
                    if status == 0 {
                        let handler = RcBlock::new(|_granted: Bool| {});
                        let _: () = msg_send![
                            cls,
                            requestAccessForMediaType: &*media_type,
                            completionHandler: &*handler
                        ];
                        return Ok(());
                    }
                }
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
            }
            "accessibility" => {
                unsafe {
                    let keys = [kAXTrustedCheckOptionPrompt as *const c_void];
                    let values = [kCFBooleanTrue];
                    let opts = CFDictionaryCreate(
                        std::ptr::null(),
                        keys.as_ptr(),
                        values.as_ptr(),
                        1,
                        std::ptr::null(),
                        std::ptr::null(),
                    );
                    if !opts.is_null() {
                        let _ = AXIsProcessTrustedWithOptions(opts);
                        CFRelease(opts);
                    }
                }
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            "input_monitoring" => {
                unsafe {
                    let _ = CGRequestListenEventAccess();
                }
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
            _ => "x-apple.systempreferences:com.apple.preference.security",
        };
        Command::new("open")
            .arg(url)
            .status()
            .map_err(|e| CoreError::Permission(format!("打开系统设置失败: {e}")))?;
        Ok(())
    }

    pub fn current_foreground_target() -> Result<ForegroundTarget, CoreError> {
        unsafe {
            let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if ws.is_null() {
                return Err(CoreError::Inject("NSWorkspace unavailable".into()));
            }
            let app: *mut AnyObject = msg_send![ws, frontmostApplication];
            if app.is_null() {
                return Ok(ForegroundTarget {
                    app_id: "unknown".into(),
                    app_name: "Unknown".into(),
                    process_id: 0,
                    window_id: 0,
                });
            }

            let pid: i32 = msg_send![app, processIdentifier];
            let bundle_ptr: *mut NSString = msg_send![app, bundleIdentifier];
            let name_ptr: *mut NSString = msg_send![app, localizedName];

            let app_name = if name_ptr.is_null() {
                "Unknown".to_string()
            } else {
                (*name_ptr).to_string()
            };
            let app_id = if bundle_ptr.is_null() {
                if app_name != "Unknown" && !app_name.is_empty() {
                    app_name.clone()
                } else {
                    "unknown".to_string()
                }
            } else {
                (*bundle_ptr).to_string()
            };

            Ok(ForegroundTarget {
                app_id,
                app_name,
                process_id: pid.max(0) as u32,
                window_id: 0,
            })
        }
    }

    pub fn clipboard_snapshot() -> Result<ClipboardSnapshot, CoreError> {
        unsafe {
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                return Ok(ClipboardSnapshot::default());
            }
            let items_ptr: *mut NSArray<AnyObject> = msg_send![pb, pasteboardItems];
            if items_ptr.is_null() {
                return Ok(ClipboardSnapshot::default());
            }
            let items_count: usize = msg_send![items_ptr, count];
            let mut snapshot = ClipboardSnapshot::default();

            for i in 0..items_count {
                let item: *mut AnyObject = msg_send![items_ptr, objectAtIndex: i];
                if item.is_null() {
                    continue;
                }
                let types_ptr: *mut NSArray<NSString> = msg_send![item, types];
                if types_ptr.is_null() {
                    continue;
                }
                let types_count: usize = msg_send![types_ptr, count];
                let mut saved = ClipboardItem::default();

                for j in 0..types_count {
                    let uti: *mut NSString = msg_send![types_ptr, objectAtIndex: j];
                    if uti.is_null() {
                        continue;
                    }
                    let data_ptr: *mut NSData = msg_send![item, dataForType: uti];
                    if !data_ptr.is_null() {
                        let bytes = (*data_ptr).to_vec();
                        saved.representations.insert((*uti).to_string(), bytes);
                    }
                }

                if !saved.representations.is_empty() {
                    snapshot.items.push(saved);
                }
            }

            Ok(snapshot)
        }
    }

    pub fn clipboard_write_plain_text(text: &str, transient: bool) -> Result<(), CoreError> {
        unsafe {
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                return Err(CoreError::Inject("NSPasteboard unavailable".into()));
            }
            let _: isize = msg_send![pb, clearContents];

            let utf8_type = NSString::from_str("public.utf8-plain-text");
            let ns_text = NSString::from_str(text);
            let ok: bool = msg_send![pb, setString: &*ns_text, forType: &*utf8_type];
            if !ok {
                return Err(CoreError::Inject("写入 macOS 剪贴板失败".into()));
            }

            if transient {
                let empty = NSData::new();
                let transient_type = NSString::from_str("org.nspasteboard.TransientType");
                let auto_type = NSString::from_str("org.nspasteboard.AutoGeneratedType");
                let _: bool = msg_send![pb, setData: &*empty, forType: &*transient_type];
                let _: bool = msg_send![pb, setData: &*empty, forType: &*auto_type];
            }

            Ok(())
        }
    }

    pub fn clipboard_restore(snapshot: &ClipboardSnapshot) -> Result<(), CoreError> {
        unsafe {
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                return Ok(());
            }
            let _: isize = msg_send![pb, clearContents];
            if snapshot.items.is_empty() {
                return Ok(());
            }

            let mut obj_items: Vec<Retained<AnyObject>> = Vec::with_capacity(snapshot.items.len());
            for item in &snapshot.items {
                let raw: *mut AnyObject = msg_send![class!(NSPasteboardItem), new];
                if raw.is_null() {
                    continue;
                }
                let retained = Retained::from_raw(raw).unwrap();
                for (uti, bytes) in &item.representations {
                    let ns_uti = NSString::from_str(uti);
                    let ns_data = NSData::with_bytes(bytes);
                    let _: bool = msg_send![&*retained, setData: &*ns_data, forType: &*ns_uti];
                }
                let empty = NSData::new();
                let transient_type = NSString::from_str("org.nspasteboard.TransientType");
                let _: bool = msg_send![&*retained, setData: &*empty, forType: &*transient_type];
                obj_items.push(retained);
            }

            let refs: Vec<&AnyObject> = obj_items.iter().map(|r| &**r).collect();
            let ns_array = NSArray::from_slice(&refs);
            let _: bool = msg_send![pb, writeObjects: &*ns_array];
            Ok(())
        }
    }

    pub fn post_cmd_v() -> Result<(), CoreError> {
        unsafe {
            let src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_PRIVATE);
            let down = CGEventCreateKeyboardEvent(src, K_VK_ANSI_V, true);
            let up = CGEventCreateKeyboardEvent(src, K_VK_ANSI_V, false);
            if down.is_null() || up.is_null() {
                if !down.is_null() {
                    CFRelease(down);
                }
                if !up.is_null() {
                    CFRelease(up);
                }
                if !src.is_null() {
                    CFRelease(src);
                }
                return Err(CoreError::Inject("创建 Cmd+V 模拟键盘事件失败".into()));
            }
            CGEventSetFlags(down, K_CG_EVENT_FLAG_MASK_COMMAND);
            CGEventSetFlags(up, K_CG_EVENT_FLAG_MASK_COMMAND);
            CGEventPost(K_CG_HID_EVENT_TAP, down);
            std::thread::sleep(Duration::from_millis(12));
            CGEventPost(K_CG_HID_EVENT_TAP, up);
            CFRelease(down);
            CFRelease(up);
            if !src.is_null() {
                CFRelease(src);
            }
            Ok(())
        }
    }

    struct TapContext {
        tap: CFMachPortRef,
        target_keycode: Arc<AtomicU16>,
        pressed: AtomicBool,
        on_edge: HotkeyCallback,
    }

    extern "C" fn event_tap_callback(
        _proxy: CGEventTapProxy,
        event_type: u32,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef {
        if user_info.is_null() {
            return event;
        }
        let ctx = unsafe { &*(user_info as *const TapContext) };

        if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT {
            unsafe { CGEventTapEnable(ctx.tap, true) };
            return event;
        }

        let keycode = unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) } as u16;
        let target = ctx.target_keycode.load(Ordering::Acquire);

        if event_type == K_CG_EVENT_FLAGS_CHANGED && is_modifier_keycode(target) && keycode == target {
            let flags = unsafe { CGEventGetFlags(event) };
            let mask = modifier_flag_for_keycode(target);
            let is_down = (flags & mask) != 0;
            let was_down = ctx.pressed.swap(is_down, Ordering::AcqRel);
            if is_down != was_down {
                (ctx.on_edge)(HotkeyEdge {
                    pressed: is_down,
                    at_ms: now_ms(),
                    purpose: HotkeyPurpose::Dictate,
                    chorded: false,
                });
            }
            return event;
        }

        if event_type == K_CG_EVENT_KEY_DOWN {
            if keycode == K_VK_ESCAPE {
                (ctx.on_edge)(HotkeyEdge {
                    pressed: true,
                    at_ms: now_ms(),
                    purpose: HotkeyPurpose::Cancel,
                    chorded: false,
                });
                return event;
            }

            if !is_modifier_keycode(target) && keycode == target {
                if !ctx.pressed.swap(true, Ordering::AcqRel) {
                    (ctx.on_edge)(HotkeyEdge {
                        pressed: true,
                        at_ms: now_ms(),
                        purpose: HotkeyPurpose::Dictate,
                        chorded: false,
                    });
                }
            } else if ctx.pressed.load(Ordering::Acquire) {
                // Chord cancel: user pressed another normal key while holding modifier trigger.
                ctx.pressed.store(false, Ordering::Release);
                (ctx.on_edge)(HotkeyEdge {
                    pressed: true,
                    at_ms: now_ms(),
                    purpose: HotkeyPurpose::Dictate,
                    chorded: true,
                });
            }
        } else if event_type == K_CG_EVENT_KEY_UP && !is_modifier_keycode(target) && keycode == target {
            if ctx.pressed.swap(false, Ordering::AcqRel) {
                (ctx.on_edge)(HotkeyEdge {
                    pressed: false,
                    at_ms: now_ms(),
                    purpose: HotkeyPurpose::Dictate,
                    chorded: false,
                });
            }
        }

        event
    }

    pub fn start_event_tap(
        target_keycode: Arc<AtomicU16>,
        running: Arc<AtomicBool>,
        runloop_slot: Arc<Mutex<usize>>,
        on_edge: HotkeyCallback,
    ) -> Result<(), CoreError> {
        if running.swap(true, Ordering::AcqRel) {
            return Ok(());
        }

        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<(), CoreError>>();
        std::thread::Builder::new()
            .name("voice-macos-eventtap".into())
            .spawn(move || unsafe {
                let mask = (1u64 << K_CG_EVENT_KEY_DOWN)
                    | (1u64 << K_CG_EVENT_KEY_UP)
                    | (1u64 << K_CG_EVENT_FLAGS_CHANGED);

                let ctx = Box::new(TapContext {
                    tap: std::ptr::null_mut(),
                    target_keycode,
                    pressed: AtomicBool::new(false),
                    on_edge,
                });
                let ctx_ptr = Box::into_raw(ctx);

                let tap = CGEventTapCreate(
                    K_CG_SESSION_EVENT_TAP,
                    K_CG_HEAD_INSERT_EVENT_TAP,
                    K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
                    mask,
                    event_tap_callback,
                    ctx_ptr as *mut c_void,
                );

                if tap.is_null() {
                    running.store(false, Ordering::Release);
                    drop(Box::from_raw(ctx_ptr));
                    let _ = init_tx.send(Err(CoreError::Permission(
                        "CGEventTap 创建失败，请在“隐私与安全性 -> 辅助功能/输入监控”授权本应用".into(),
                    )));
                    return;
                }

                (*ctx_ptr).tap = tap;
                let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
                let rl = CFRunLoopGetCurrent();
                if let Ok(mut guard) = runloop_slot.lock() {
                    *guard = rl as usize;
                }
                CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                CGEventTapEnable(tap, true);
                let _ = init_tx.send(Ok(()));

                CFRunLoopRun();

                if let Ok(mut guard) = runloop_slot.lock() {
                    *guard = 0;
                }
                running.store(false, Ordering::Release);
                CFRelease(source);
                CFRelease(tap);
                drop(Box::from_raw(ctx_ptr));
            })
            .map_err(|e| CoreError::Permission(format!("无法创建热键监听线程: {e}")))?;

        match init_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(res) => res,
            Err(_) => Err(CoreError::Permission("启动 macOS 全局热键监听超时".into())),
        }
    }

    pub fn stop_event_tap(runloop_slot: &Arc<Mutex<usize>>) {
        if let Ok(guard) = runloop_slot.lock() {
            if *guard != 0 {
                unsafe { CFRunLoopStop(*guard as CFRunLoopRef) };
            }
        }
    }
}

impl ForegroundProbe for MacOsPlatform {
    fn current_target(&self) -> Result<ForegroundTarget, CoreError> {
        #[cfg(target_os = "macos")]
        {
            native::current_foreground_target()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(ForegroundTarget {
                app_id: "macos.stub".into(),
                app_name: "Frontmost App".into(),
                process_id: 0,
                window_id: 0,
            })
        }
    }
}

impl PlatformSecurityProbe for MacOsPlatform {
    fn check_injection_allowed(&self, target: &ForegroundTarget) -> InjectionGateCheck {
        #[cfg(target_os = "macos")]
        {
            if native::is_secure_input_enabled() {
                return InjectionGateCheck::Blocked {
                    reason: FallbackReason::SecureInputLocked,
                    detail: Some("当前处于密码框或应用安全输入模式".into()),
                };
            }
            if !native::has_focused_editable_input(target) {
                return InjectionGateCheck::Blocked {
                    reason: FallbackReason::NoFocusedInput,
                    detail: Some("当前未聚焦到可输入区域，文字已保留在剪贴板".into()),
                };
            }
        }
        InjectionGateCheck::Allowed
    }
}

impl ClipboardBackend for MacOsPlatform {
    fn snapshot(&self) -> Result<ClipboardSnapshot, CoreError> {
        #[cfg(target_os = "macos")]
        {
            native::clipboard_snapshot()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(ClipboardSnapshot::default())
        }
    }

    fn write_plain_text(&self, text: &str, transient: bool) -> Result<(), CoreError> {
        #[cfg(target_os = "macos")]
        {
            native::clipboard_write_plain_text(text, transient)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (text, transient);
            Ok(())
        }
    }

    fn write_delayed_text_and_paste(
        &self,
        text: &str,
        _receipt_timeout: Duration,
    ) -> Result<PasteReceipt, CoreError> {
        let start = Instant::now();
        #[cfg(target_os = "macos")]
        {
            native::clipboard_write_plain_text(text, true)?;
            native::post_cmd_v()?;
            std::thread::sleep(Duration::from_millis(85));
            Ok(PasteReceipt {
                consumed_by_target: true,
                waited_ms: start.elapsed().as_millis() as u64,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = text;
            Ok(PasteReceipt {
                consumed_by_target: false,
                waited_ms: start.elapsed().as_millis() as u64,
            })
        }
    }

    fn restore(&self, snapshot: &ClipboardSnapshot) -> Result<(), CoreError> {
        #[cfg(target_os = "macos")]
        {
            native::clipboard_restore(snapshot)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = snapshot;
            Ok(())
        }
    }
}

impl GlobalHotkeyListener for MacOsPlatform {
    fn start(&self, binding: &str, on_edge: HotkeyCallback) -> Result<(), CoreError> {
        self.target_keycode
            .store(binding_to_macos_keycode(binding), Ordering::Release);
        #[cfg(target_os = "macos")]
        {
            native::start_event_tap(
                Arc::clone(&self.target_keycode),
                Arc::clone(&self.hotkey_running),
                Arc::clone(&self.runloop_ref),
                on_edge,
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = on_edge;
            Ok(())
        }
    }

    fn update_binding(&self, binding: &str) -> Result<(), CoreError> {
        self.target_keycode
            .store(binding_to_macos_keycode(binding), Ordering::Release);
        Ok(())
    }

    fn stop(&self) -> Result<(), CoreError> {
        #[cfg(target_os = "macos")]
        {
            native::stop_event_tap(&self.runloop_ref);
        }
        Ok(())
    }
}

pub fn inspect_permissions() -> PermissionSnapshot {
    #[cfg(target_os = "macos")]
    {
        native::inspect_permissions()
    }
    #[cfg(not(target_os = "macos"))]
    {
        PermissionSnapshot {
            microphone: PermissionState::NotDetermined,
            accessibility: PermissionState::NotDetermined,
            input_monitoring: PermissionState::NotDetermined,
            platform: "macos".into(),
        }
    }
}

pub fn open_permission_settings(kind: &str) -> Result<(), CoreError> {
    #[cfg(target_os = "macos")]
    {
        native::open_permission_settings(kind)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        Ok(())
    }
}

pub fn focused_window_center() -> Option<ActivePoint> {
    #[cfg(target_os = "macos")]
    {
        native::focused_window_center()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn configure_non_activating_overlay(ns_window: *mut std::ffi::c_void) {
    #[cfg(target_os = "macos")]
    {
        native::configure_non_activating_overlay(ns_window);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ns_window;
    }
}

pub fn show_overlay_non_activating(ns_window: *mut std::ffi::c_void) {
    #[cfg(target_os = "macos")]
    {
        native::show_overlay_non_activating(ns_window);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ns_window;
    }
}

pub fn hide_overlay_non_activating(ns_window: *mut std::ffi::c_void) {
    #[cfg(target_os = "macos")]
    {
        native::hide_overlay_non_activating(ns_window);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ns_window;
    }
}
