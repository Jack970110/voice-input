use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter};

const MAX_IN_MEMORY_LOGS: usize = 200;
pub const EVENT_RUNTIME_LOG: &str = "runtime:log";

#[derive(Debug, Clone, serde::Serialize)]
pub struct RuntimeLogEvent {
    pub level: String,
    pub message: String,
    pub line: String,
}

pub struct RuntimeLogger {
    log_path: PathBuf,
    app: Option<AppHandle>,
    recent: Mutex<VecDeque<String>>,
}

impl RuntimeLogger {
    pub fn new(log_path: PathBuf) -> Self {
        Self {
            log_path,
            app: None,
            recent: Mutex::new(VecDeque::with_capacity(MAX_IN_MEMORY_LOGS)),
        }
    }

    pub fn with_app(log_path: PathBuf, app: AppHandle) -> Self {
        Self {
            log_path,
            app: Some(app),
            recent: Mutex::new(VecDeque::with_capacity(MAX_IN_MEMORY_LOGS)),
        }
    }

    pub fn log_path(&self) -> String {
        self.log_path.display().to_string()
    }

    pub fn log(&self, level: &str, message: impl AsRef<str>) {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let msg = message.as_ref().to_string();
        let line = format!("[{secs}] [{level}] {msg}");
        eprintln!("{line}");

        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = writeln!(file, "{line}");
        }

        if let Ok(mut buf) = self.recent.lock() {
            if buf.len() >= MAX_IN_MEMORY_LOGS {
                buf.pop_front();
            }
            buf.push_back(line.clone());
        }

        if let Some(app) = &self.app {
            let _ = app.emit(
                EVENT_RUNTIME_LOG,
                RuntimeLogEvent {
                    level: level.to_string(),
                    message: msg,
                    line,
                },
            );
        }
    }

    pub fn recent_lines(&self) -> Vec<String> {
        self.recent
            .lock()
            .map(|b| b.iter().cloned().collect())
            .unwrap_or_default()
    }
}
