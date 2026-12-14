use rusqlite::Connection;
use voice_core::CoreError;

const INITIAL_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS history (
    id TEXT PRIMARY KEY,
    created_at_ms INTEGER NOT NULL,
    raw_text TEXT NOT NULL,
    final_text TEXT NOT NULL,
    refined INTEGER NOT NULL DEFAULT 0,
    app_id TEXT,
    scene_id TEXT,
    asr_provider TEXT NOT NULL,
    llm_provider TEXT,
    duration_ms INTEGER NOT NULL,
    asr_ms INTEGER NOT NULL,
    refine_ms INTEGER,
    delivery_via TEXT NOT NULL,
    fallback_reason TEXT,
    starred INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_history_created ON history(created_at_ms DESC);

CREATE TABLE IF NOT EXISTS dictionary_entries (
    id TEXT PRIMARY KEY,
    term TEXT NOT NULL UNIQUE,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS replacement_rules (
    id TEXT PRIMARY KEY,
    pattern TEXT NOT NULL,
    replacement TEXT NOT NULL,
    is_regex INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS app_scene_mappings (
    app_id TEXT PRIMARY KEY,
    scene_id TEXT NOT NULL,
    custom_prompt TEXT
);
"#;

pub fn apply_migrations(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch(INITIAL_SCHEMA_SQL)
        .map_err(|e| CoreError::Storage(e.to_string()))
}
