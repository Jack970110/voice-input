use tauri::{AppHandle, Manager, PhysicalPosition};
use tauri::Monitor;
use voice_platform::ActivePoint;

fn resolve_active_monitor(app: &AppHandle, overlay: &tauri::WebviewWindow) -> Option<Monitor> {
    let monitors = overlay.available_monitors().unwrap_or_default();
    if !monitors.is_empty() {
        // 1. Prefer the monitor containing the currently focused application window.
        if let Some(pt) = voice_platform::focused_window_center() {
            for m in &monitors {
                let pos = m.position();
                let size = m.size();
                let scale = m.scale_factor().max(1.0);
                let inside = match pt {
                    ActivePoint::Logical(cx, cy) => {
                        let lx = pos.x as f64 / scale;
                        let ly = pos.y as f64 / scale;
                        let lw = size.width as f64 / scale;
                        let lh = size.height as f64 / scale;
                        cx >= lx && cx < lx + lw && cy >= ly && cy < ly + lh
                    }
                    ActivePoint::Physical(cx, cy) => {
                        let px = pos.x as f64;
                        let py = pos.y as f64;
                        let pw = size.width as f64;
                        let ph = size.height as f64;
                        cx >= px && cx < px + pw && cy >= py && cy < py + ph
                    }
                };
                if inside {
                    return Some(m.clone());
                }
            }
        }

        // 2. Fallback to the monitor containing the current mouse cursor (physical coords).
        if let Ok(cursor) = app.cursor_position() {
            for m in &monitors {
                let pos = m.position();
                let size = m.size();
                let px = pos.x as f64;
                let py = pos.y as f64;
                let pw = size.width as f64;
                let ph = size.height as f64;
                if cursor.x >= px && cursor.x < px + pw && cursor.y >= py && cursor.y < py + ph {
                    return Some(m.clone());
                }
            }
        }
    }

    overlay
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| overlay.primary_monitor().ok().flatten())
}

pub fn position_overlay_bottom_center(app: &AppHandle) {
    if let Some(overlay) = app.get_webview_window("overlay") {
        if let Some(monitor) = resolve_active_monitor(app, &overlay) {
            let mon_pos = monitor.position();
            let mon_size = monitor.size();
            let scale = monitor.scale_factor();
            let win_size = overlay
                .outer_size()
                .unwrap_or_else(|_| tauri::PhysicalSize::new((360.0 * scale) as u32, (140.0 * scale) as u32));
            let x = mon_pos.x + ((mon_size.width as i32 - win_size.width as i32) / 2);
            let margin_bottom = (96.0 * scale) as i32;
            let y = mon_pos.y + (mon_size.height as i32 - win_size.height as i32 - margin_bottom).max(40);
            let _ = overlay.set_position(PhysicalPosition::new(x, y));
        }
    }
}

/// Applies OS-native non-activating floating behaviors to the pre-warmed `overlay` window.
pub fn configure_overlay_window(app: &AppHandle, always_show: bool) {
    if let Some(overlay) = app.get_webview_window("overlay") {
        let _ = overlay.set_always_on_top(true);
        let _ = overlay.set_visible_on_all_workspaces(true);
        #[cfg(target_os = "macos")]
        {
            let ov = overlay.clone();
            let _ = app.run_on_main_thread(move || {
                if let Ok(ns_win) = ov.ns_window() {
                    voice_platform::configure_non_activating_overlay(ns_win);
                }
            });
        }
        position_overlay_bottom_center(app);
        if always_show {
            show_overlay_without_focus(app);
        } else {
            hide_overlay_window(app);
        }
    }
}

pub fn show_overlay_without_focus(app: &AppHandle) {
    position_overlay_bottom_center(app);
    if let Some(overlay) = app.get_webview_window("overlay") {
        #[cfg(target_os = "macos")]
        {
            let ov = overlay.clone();
            let _ = app.run_on_main_thread(move || {
                if let Ok(ns_win) = ov.ns_window() {
                    voice_platform::configure_non_activating_overlay(ns_win);
                    if voice_platform::show_overlay_non_activating(ns_win) {
                        return;
                    }
                }
                let _ = ov.show();
            });
            return;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = overlay.show();
    }
}

pub fn hide_overlay_window(app: &AppHandle) {
    if let Some(overlay) = app.get_webview_window("overlay") {
        #[cfg(target_os = "macos")]
        {
            let ov = overlay.clone();
            let _ = app.run_on_main_thread(move || {
                if let Ok(ns_win) = ov.ns_window() {
                    if voice_platform::hide_overlay_non_activating(ns_win) {
                        return;
                    }
                }
                let _ = ov.hide();
            });
            return;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = overlay.hide();
    }
}

/// Switches to floating capsule mode: keeps the non-activating overlay visible on top across
/// all Spaces and hides the main configuration window into the menu bar tray.
pub fn enter_floating_mode(app: &AppHandle) {
    show_overlay_without_focus(app);
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
}

pub fn toggle_overlay_window(app: &AppHandle) -> bool {
    if let Some(overlay) = app.get_webview_window("overlay") {
        let visible = overlay.is_visible().unwrap_or(false);
        if visible {
            hide_overlay_window(app);
            return false;
        } else {
            show_overlay_without_focus(app);
            return true;
        }
    }
    false
}
