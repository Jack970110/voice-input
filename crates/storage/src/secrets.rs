use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use voice_core::CoreError;

const SERVICE_NAME: &str = "com.voiceinput.desktop";

/// Abstract credential store backed by macOS Keychain / Windows Credential Manager (`keyring` crate).
pub trait SecretStore: Send + Sync {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), CoreError>;
    fn get_secret(&self, key: &str) -> Result<Option<String>, CoreError>;
    fn delete_secret(&self, key: &str) -> Result<(), CoreError>;
}

/// Production secret store writing to macOS Keychain / Windows Credential Manager.
#[derive(Debug, Default, Clone)]
pub struct OsKeyringSecretStore {
    service: String,
}

impl OsKeyringSecretStore {
    pub fn new() -> Self {
        Self {
            service: SERVICE_NAME.to_string(),
        }
    }
}

impl SecretStore for OsKeyringSecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), CoreError> {
        let entry = keyring::Entry::new(&self.service, key)
            .map_err(|e| CoreError::Storage(format!("初始化系统钥匙串失败: {e}")))?;
        entry
            .set_password(value)
            .map_err(|e| CoreError::Storage(format!("写入系统钥匙串失败: {e}")))
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, CoreError> {
        let entry = keyring::Entry::new(&self.service, key)
            .map_err(|e| CoreError::Storage(format!("初始化系统钥匙串失败: {e}")))?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CoreError::Storage(format!("读取系统钥匙串失败: {e}"))),
        }
    }

    fn delete_secret(&self, key: &str) -> Result<(), CoreError> {
        let entry = keyring::Entry::new(&self.service, key)
            .map_err(|e| CoreError::Storage(format!("初始化系统钥匙串失败: {e}")))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(CoreError::Storage(format!("删除系统钥匙串失败: {e}"))),
        }
    }
}

#[derive(Default)]
pub struct InMemorySecretStore {
    values: Mutex<HashMap<String, String>>,
}

impl SecretStore for InMemorySecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), CoreError> {
        let mut map = self
            .values
            .lock()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        map.insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, CoreError> {
        let map = self
            .values
            .lock()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(map.get(key).cloned())
    }

    fn delete_secret(&self, key: &str) -> Result<(), CoreError> {
        let mut map = self
            .values
            .lock()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        map.remove(key);
        Ok(())
    }
}

/// Local user-only (`chmod 0600` on Unix) JSON secret store with in-memory cache.
/// Avoids macOS Login Keychain password prompts on unsigned / ad-hoc recompiled binaries.
pub struct FileSecretStore {
    path: PathBuf,
    values: Mutex<HashMap<String, String>>,
}

impl FileSecretStore {
    pub fn open(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        let initial = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<HashMap<String, String>>(&raw).ok())
            .unwrap_or_default();
        Self {
            path,
            values: Mutex::new(initial),
        }
    }

    fn persist(&self, map: &HashMap<String, String>) -> Result<(), CoreError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| CoreError::Storage(format!("创建密钥目录失败: {e}")))?;
        }
        let json = serde_json::to_string_pretty(map)
            .map_err(|e| CoreError::Storage(format!("序列化密钥失败: {e}")))?;
        std::fs::write(&self.path, json)
            .map_err(|e| CoreError::Storage(format!("写入密钥文件失败: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            let _ = std::fs::set_permissions(&self.path, perms);
        }
        Ok(())
    }
}

impl SecretStore for FileSecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), CoreError> {
        let mut map = self
            .values
            .lock()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        map.insert(key.to_string(), value.to_string());
        self.persist(&map)
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, CoreError> {
        let map = self
            .values
            .lock()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(map.get(key).cloned())
    }

    fn delete_secret(&self, key: &str) -> Result<(), CoreError> {
        let mut map = self
            .values
            .lock()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        map.remove(key);
        self.persist(&map)
    }
}
