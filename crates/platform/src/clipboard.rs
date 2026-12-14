use std::collections::BTreeMap;
use std::time::Duration;

use voice_core::CoreError;

#[derive(Debug, Clone, Default)]
pub struct ClipboardItem {
    /// Map of platform UTI / Win32 format identifier -> raw bytes.
    pub representations: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct ClipboardSnapshot {
    pub items: Vec<ClipboardItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasteReceipt {
    pub consumed_by_target: bool,
    pub waited_ms: u64,
}

/// Platform clipboard & simulated paste backend supporting:
/// - full-format snapshot/restore
/// - anti-history-manager markers (`org.nspasteboard.TransientType` / `ExcludeClipboardContentFromMonitorProcessing`)
/// - delayed rendering read receipt (`NSPasteboardItemDataProvider` / `WM_RENDERFORMAT`)
pub trait ClipboardBackend: Send + Sync {
    fn snapshot(&self) -> Result<ClipboardSnapshot, CoreError>;
    fn write_plain_text(&self, text: &str, transient: bool) -> Result<(), CoreError>;
    fn write_delayed_text_and_paste(
        &self,
        text: &str,
        receipt_timeout: Duration,
    ) -> Result<PasteReceipt, CoreError>;
    fn restore(&self, snapshot: &ClipboardSnapshot) -> Result<(), CoreError>;
}
