use std::sync::Arc;
use std::time::{Duration, Instant};

use voice_core::ports::{ForegroundProbe, TextInjector};
use voice_core::{CoreError, FallbackReason, ForegroundTarget, InjectionOutcome};

use crate::clipboard::ClipboardBackend;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InjectionGateCheck {
    Allowed,
    Blocked {
        reason: FallbackReason,
        detail: Option<String>,
    },
}

/// Platform-specific pre-flight security check:
/// - macOS: `IsSecureEventInputEnabled()` + `kCGSSessionSecureInputPID`
/// - Windows: Foreground process token Integrity Level vs current process (UIPI)
pub trait PlatformSecurityProbe: Send + Sync {
    fn check_injection_allowed(&self, target: &ForegroundTarget) -> InjectionGateCheck;
}

pub struct TransactionTextInjector {
    foreground: Arc<dyn ForegroundProbe>,
    security: Arc<dyn PlatformSecurityProbe>,
    clipboard: Arc<dyn ClipboardBackend>,
    reliable_paste_enabled: bool,
    receipt_timeout: Duration,
    post_receipt_settle: Duration,
    fixed_restore_delay: Duration,
}

impl TransactionTextInjector {
    pub fn new(
        foreground: Arc<dyn ForegroundProbe>,
        security: Arc<dyn PlatformSecurityProbe>,
        clipboard: Arc<dyn ClipboardBackend>,
    ) -> Self {
        Self {
            foreground,
            security,
            clipboard,
            reliable_paste_enabled: true,
            receipt_timeout: Duration::from_millis(500),
            post_receipt_settle: Duration::from_millis(45),
            fixed_restore_delay: Duration::from_millis(120),
        }
    }
}

impl TextInjector for TransactionTextInjector {
    fn inject(
        &self,
        text: &str,
        expected: &ForegroundTarget,
        clipboard_only: bool,
    ) -> Result<InjectionOutcome, CoreError> {
        let start = Instant::now();

        if clipboard_only {
            self.clipboard.write_plain_text(text, false)?;
            return Ok(InjectionOutcome::ClipboardFallback {
                reason: FallbackReason::UserClipboardOnlyMode,
                detail: None,
            });
        }

        // Step 1: Verify active target window has not switched and OS security gates allow paste.
        if let Ok(current) = self.foreground.current_target() {
            if expected.process_id != 0 && !current.same_target(expected) {
                self.clipboard.write_plain_text(text, false)?;
                return Ok(InjectionOutcome::ClipboardFallback {
                    reason: FallbackReason::TargetWindowChanged,
                    detail: Some(format!("{} -> {}", expected.app_name, current.app_name)),
                });
            }
        }

        if let InjectionGateCheck::Blocked { reason, detail } =
            self.security.check_injection_allowed(expected)
        {
            self.clipboard.write_plain_text(text, false)?;
            return Ok(InjectionOutcome::ClipboardFallback { reason, detail });
        }

        // Step 2: Capture full-format clipboard snapshot (empty snapshot allowed if OS denies read).
        let snapshot = self.clipboard.snapshot().unwrap_or_default();

        // Step 3 & 4: Write transient text + simulate layout-independent Cmd+V / Ctrl+V.
        let receipt = if self.reliable_paste_enabled {
            self.clipboard
                .write_delayed_text_and_paste(text, self.receipt_timeout)?
        } else {
            self.clipboard.write_plain_text(text, true)?;
            std::thread::sleep(self.fixed_restore_delay);
            crate::clipboard::PasteReceipt {
                consumed_by_target: true,
                waited_ms: self.fixed_restore_delay.as_millis() as u64,
            }
        };

        // Step 5: Settle briefly after target read receipt, then restore original clipboard.
        if receipt.consumed_by_target {
            std::thread::sleep(self.post_receipt_settle);
        }
        let _ = self.clipboard.restore(&snapshot);

        Ok(InjectionOutcome::Pasted {
            receipt_received: receipt.consumed_by_target,
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    }
}
