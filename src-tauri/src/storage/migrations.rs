use rusqlite::{Connection, TransactionBehavior};

use super::StorageError;

/// Ordered schema migrations. The index + 1 is the schema version stored in
/// `PRAGMA user_version`. Existing entries must never be edited once released.
const MIGRATIONS: &[&str] = &[
    include_str!("../../migrations/0001_init.sql"),
    include_str!("../../migrations/0002_runtime.sql"),
    include_str!("../../migrations/0003_chat.sql"),
    include_str!("../../migrations/0004_metrics.sql"),
];

/// Schema version this build of the application expects.
pub const LATEST_VERSION: u32 = MIGRATIONS.len() as u32;

pub fn current_version(conn: &Connection) -> Result<u32, StorageError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    u32::try_from(version).map_err(|_| StorageError::InvalidSchemaVersion(version))
}

/// Applies pending migrations, each in its own immediate transaction together
/// with the version bump, so a failure leaves the database at the last
/// fully applied version. Never deletes or recreates the database.
pub fn apply(conn: &mut Connection) -> Result<u32, StorageError> {
    let mut version = current_version(conn)?;
    if version > LATEST_VERSION {
        return Err(StorageError::NewerSchema {
            found: version,
            supported: LATEST_VERSION,
        });
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        let target =
            u32::try_from(index + 1).map_err(|_| StorageError::InvalidSchemaVersion(-1))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(sql)
            .map_err(|source| StorageError::Migration {
                version: target,
                source,
            })?;
        // PRAGMA does not accept bound parameters; `target` is a trusted integer.
        tx.pragma_update(None, "user_version", target)?;
        tx.commit()?;
        version = target;
    }
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A v0.3.0 database (schema 3) with a chat: migration 0004 keeps every
    /// message and conversation, adds empty metrics, and moves only the 16K
    /// profile to the q8_0 KV cache (owner decision 2026-12-22).
    #[test]
    fn migration_0004_keeps_chats_and_switches_only_16k_to_q8_0() {
        let mut conn = Connection::open_in_memory().expect("memory");
        for sql in &MIGRATIONS[..3] {
            conn.execute_batch(sql).expect("old migration");
        }
        conn.pragma_update(None, "user_version", 3)
            .expect("version");
        conn.execute_batch(
            "INSERT INTO conversations(id, title, title_source) VALUES (1, 'Чат v0.3.0', 'user');
             INSERT INTO messages(id, conversation_id, role, content, status)
                 VALUES (1, 1, 'user', 'Вопрос', 'complete');
             INSERT INTO messages(id, conversation_id, parent_id, role, content, status,
                 prompt_tokens, completion_tokens, decode_tps)
                 VALUES (2, 1, 1, 'assistant', 'Ответ', 'complete', 82, 40, 51.5);",
        )
        .expect("v0.3.0 data");

        assert_eq!(apply(&mut conn).expect("migrate"), LATEST_VERSION);

        let row: (String, i64, f64, Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT content, completion_tokens, decode_tps, ttft_ms, reasoning_mode
                 FROM messages WHERE id = 2",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .expect("reply");
        assert_eq!(row, ("Ответ".into(), 40, 51.5, None, None));
        let chat: (String, Option<String>) = conn
            .query_row(
                "SELECT title, reasoning_mode FROM conversations WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("chat");
        assert_eq!(chat, ("Чат v0.3.0".into(), None));
        let profiles: Vec<(String, i64, String)> = conn
            .prepare("SELECT id, ctx_size, cache_type FROM model_profiles ORDER BY sort_order")
            .expect("prepare")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(
            profiles,
            vec![
                ("bonsai-8k".into(), 8192, "f16".into()),
                ("bonsai-16k".into(), 16384, "q8_0".into())
            ]
        );
        // Values outside the allowlists are refused by the database too.
        assert!(
            conn.execute(
                "UPDATE messages SET reasoning_mode = 'xhigh' WHERE id = 2",
                []
            )
            .is_err()
        );
        assert!(
            conn.execute(
                "UPDATE messages SET draft_n = 3, draft_accepted = 4 WHERE id = 2",
                []
            )
            .is_err()
        );
    }
}
