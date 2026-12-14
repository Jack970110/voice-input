use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use uuid::Uuid;
use voice_core::ports::HistoryStore;
use voice_core::{
    AppSceneMapping, CoreError, DictionaryEntry, HistoryEntry, ReplacementRule, SceneCategory,
};

use crate::migrations::apply_migrations;

const MAX_UNSTARRED_HISTORY_ROWS: i64 = 20_000;

pub struct SqliteStorage {
    conn: Mutex<Connection>,
}

impl SqliteStorage {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let conn = Connection::open(path).map_err(|e| CoreError::Storage(e.to_string()))?;
        apply_migrations(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> Result<Self, CoreError> {
        let conn = Connection::open_in_memory().map_err(|e| CoreError::Storage(e.to_string()))?;
        apply_migrations(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn list_history(
        &self,
        limit: usize,
        query: Option<&str>,
    ) -> Result<Vec<HistoryEntry>, CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        let pattern = query.map(|q| format!("%{}%", q.trim()));

        let mut stmt = if pattern.is_some() {
            conn.prepare(
                "SELECT id, created_at_ms, raw_text, final_text, refined, app_id, scene_id,
                        asr_provider, llm_provider, duration_ms, asr_ms, refine_ms,
                        delivery_via, fallback_reason, starred
                 FROM history
                 WHERE final_text LIKE ?1 OR raw_text LIKE ?1
                 ORDER BY created_at_ms DESC
                 LIMIT ?2",
            )
        } else {
            conn.prepare(
                "SELECT id, created_at_ms, raw_text, final_text, refined, app_id, scene_id,
                        asr_provider, llm_provider, duration_ms, asr_ms, refine_ms,
                        delivery_via, fallback_reason, starred
                 FROM history
                 ORDER BY created_at_ms DESC
                 LIMIT ?1",
            )
        }
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<HistoryEntry> {
            Ok(HistoryEntry {
                id: row.get(0)?,
                created_at_ms: row.get(1)?,
                raw_text: row.get(2)?,
                final_text: row.get(3)?,
                refined: row.get::<_, i64>(4)? != 0,
                app_id: row.get(5)?,
                scene_id: row.get(6)?,
                asr_provider: row.get(7)?,
                llm_provider: row.get(8)?,
                duration_ms: row.get::<_, i64>(9)? as u64,
                asr_ms: row.get::<_, i64>(10)? as u64,
                refine_ms: row.get::<_, Option<i64>>(11)?.map(|v| v as u64),
                delivery_via: row.get(12)?,
                fallback_reason: row.get(13)?,
                starred: row.get::<_, i64>(14)? != 0,
            })
        };

        let rows = if let Some(pat) = pattern {
            stmt.query_map(params![pat, limit as i64], map_row)
        } else {
            stmt.query_map(params![limit as i64], map_row)
        }
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|e| CoreError::Storage(e.to_string()))?);
        }
        Ok(items)
    }

    pub fn delete_history(&self, id: &str) -> Result<(), CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        conn.execute("DELETE FROM history WHERE id = ?1", params![id])
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn list_dictionary(&self) -> Result<Vec<DictionaryEntry>, CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, term, enabled, created_at_ms FROM dictionary_entries ORDER BY created_at_ms DESC",
            )
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(DictionaryEntry {
                    id: row.get(0)?,
                    term: row.get(1)?,
                    enabled: row.get::<_, i64>(2)? != 0,
                    created_at_ms: row.get(3)?,
                })
            })
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| CoreError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn upsert_dictionary_term(
        &self,
        term: &str,
        enabled: bool,
        created_at_ms: i64,
    ) -> Result<DictionaryEntry, CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        let id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO dictionary_entries (id, term, enabled, created_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(term) DO UPDATE SET enabled = excluded.enabled",
            params![id, term.trim(), i64::from(enabled), created_at_ms],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        Ok(DictionaryEntry {
            id,
            term: term.trim().to_string(),
            enabled,
            created_at_ms,
        })
    }

    pub fn delete_dictionary_term(&self, id: &str) -> Result<(), CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        conn.execute("DELETE FROM dictionary_entries WHERE id = ?1", params![id])
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn list_replacement_rules(&self) -> Result<Vec<ReplacementRule>, CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare("SELECT id, pattern, replacement, is_regex, enabled FROM replacement_rules")
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(ReplacementRule {
                    id: row.get(0)?,
                    pattern: row.get(1)?,
                    replacement: row.get(2)?,
                    is_regex: row.get::<_, i64>(3)? != 0,
                    enabled: row.get::<_, i64>(4)? != 0,
                })
            })
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| CoreError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn list_scene_mappings(&self) -> Result<Vec<AppSceneMapping>, CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        let mut stmt = conn
            .prepare("SELECT app_id, scene_id, custom_prompt FROM app_scene_mappings")
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let rows = stmt
            .query_map([], |row| {
                let raw_scene: String = row.get(1)?;
                let scene_id = serde_json::from_str::<SceneCategory>(&format!("\"{raw_scene}\""))
                    .unwrap_or(SceneCategory::Doc);
                Ok(AppSceneMapping {
                    app_id: row.get(0)?,
                    scene_id,
                    custom_prompt: row.get(2)?,
                })
            })
            .map_err(|e| CoreError::Storage(e.to_string()))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| CoreError::Storage(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn upsert_scene_mapping(&self, mapping: &AppSceneMapping) -> Result<(), CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        let scene_str = serde_json::to_string(&mapping.scene_id)
            .map_err(|e| CoreError::Storage(e.to_string()))?
            .trim_matches('"')
            .to_string();

        conn.execute(
            "INSERT INTO app_scene_mappings (app_id, scene_id, custom_prompt)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(app_id) DO UPDATE SET scene_id = excluded.scene_id, custom_prompt = excluded.custom_prompt",
            params![mapping.app_id, scene_str, mapping.custom_prompt],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(())
    }
}

impl HistoryStore for SqliteStorage {
    fn insert_history(&self, entry: &HistoryEntry) -> Result<(), CoreError> {
        let conn = self.conn.lock().map_err(|e| CoreError::Storage(e.to_string()))?;
        conn.execute(
            "INSERT INTO history (
                id, created_at_ms, raw_text, final_text, refined, app_id, scene_id,
                asr_provider, llm_provider, duration_ms, asr_ms, refine_ms,
                delivery_via, fallback_reason, starred
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                entry.id,
                entry.created_at_ms,
                entry.raw_text,
                entry.final_text,
                i64::from(entry.refined),
                entry.app_id,
                entry.scene_id,
                entry.asr_provider,
                entry.llm_provider,
                entry.duration_ms as i64,
                entry.asr_ms as i64,
                entry.refine_ms.map(|v| v as i64),
                entry.delivery_via,
                entry.fallback_reason,
                i64::from(entry.starred),
            ],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        // Prune oldest unstarred entries beyond the 20,000 cap.
        conn.execute(
            "DELETE FROM history WHERE id IN (
                SELECT id FROM history WHERE starred = 0
                ORDER BY created_at_ms DESC LIMIT -1 OFFSET ?1
            )",
            params![MAX_UNSTARRED_HISTORY_ROWS],
        )
        .map_err(|e| CoreError::Storage(e.to_string()))?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_and_queries_history_dictionary_and_scenes() {
        let store = SqliteStorage::open_in_memory().unwrap();
        let entry = HistoryEntry {
            id: "h-1".into(),
            created_at_ms: 1_700_000_000_000,
            raw_text: "嗯下午开会".into(),
            final_text: "下午开会。".into(),
            refined: true,
            app_id: Some("com.tencent.xinWeChat".into()),
            scene_id: Some("chat".into()),
            asr_provider: "aliyun_fun_asr".into(),
            llm_provider: Some("aliyun_qwen_flash".into()),
            duration_ms: 1_500,
            asr_ms: 210,
            refine_ms: Some(320),
            delivery_via: "pasted".into(),
            fallback_reason: None,
            starred: false,
        };
        store.insert_history(&entry).unwrap();
        let found = store.list_history(10, Some("开会")).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].final_text, "下午开会。");

        store
            .upsert_dictionary_term("Tauri v2", true, 1_700_000_000_000)
            .unwrap();
        assert_eq!(store.list_dictionary().unwrap().len(), 1);

        store
            .upsert_scene_mapping(&AppSceneMapping {
                app_id: "com.microsoft.VSCode".into(),
                scene_id: SceneCategory::Code,
                custom_prompt: None,
            })
            .unwrap();
        assert_eq!(store.list_scene_mappings().unwrap()[0].scene_id, SceneCategory::Code);
    }
}
