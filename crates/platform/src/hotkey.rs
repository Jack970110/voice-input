use voice_core::{CoreError, HotkeyEdge};

pub type HotkeyCallback = Box<dyn Fn(HotkeyEdge) + Send + Sync>;

/// Low-level OS keyboard hook abstraction (`CGEventTap` on macOS, `WH_KEYBOARD_LL` on Windows).
/// Must deliver distinct press/release edges for single modifier keys and emit `chorded = true`
/// whenever another non-modifier key is pressed while holding the trigger key.
pub trait GlobalHotkeyListener: Send + Sync {
    fn start(&self, binding: &str, on_edge: HotkeyCallback) -> Result<(), CoreError>;
    fn update_binding(&self, binding: &str) -> Result<(), CoreError>;
    fn stop(&self) -> Result<(), CoreError>;
}
