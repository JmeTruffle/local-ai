//! Model profiles stored in SQLite (migrations 0002, 0004).

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::StorageError;
use crate::runtime::profile::{CacheType, ModelProfile};

const COLUMNS: &str = "id, name, ctx_size, gpu_layers, parallel, cache_ram_mib, port, cache_type";

fn from_row(row: &Row<'_>) -> rusqlite::Result<ModelProfile> {
    Ok(ModelProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        ctx_size: row.get(2)?,
        gpu_layers: row.get(3)?,
        parallel: row.get(4)?,
        cache_ram_mib: row.get(5)?,
        port: row.get(6)?,
        cache_type: {
            let value: String = row.get(7)?;
            CacheType::parse(&value).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(7, value, rusqlite::types::Type::Text)
            })?
        },
    })
}

pub fn list(conn: &Connection) -> Result<Vec<ModelProfile>, StorageError> {
    let mut statement = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM model_profiles ORDER BY sort_order, id"
    ))?;
    let rows = statement.query_map([], from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<ModelProfile>, StorageError> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM model_profiles WHERE id = ?1"),
            params![id],
            from_row,
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

    fn db() -> Connection {
        let mut conn = Connection::open_in_memory().expect("memory");
        migrations::apply(&mut conn).expect("migrate");
        conn
    }

    #[test]
    fn seeds_two_owner_profiles_16k_with_q8_0_cache() {
        let profiles = list(&db()).expect("list");
        let summary: Vec<_> = profiles
            .iter()
            .map(|p| {
                (
                    p.id.as_str(),
                    p.ctx_size,
                    p.gpu_layers,
                    p.parallel,
                    p.cache_ram_mib,
                    p.port,
                    p.cache_type,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("bonsai-8k", 8192, 99, 1, 0, 8080, CacheType::F16),
                ("bonsai-16k", 16384, 99, 1, 0, 8080, CacheType::Q8_0)
            ]
        );
    }

    #[test]
    fn constraints_reject_out_of_range_values() {
        let conn = db();
        let result = conn.execute(
            "UPDATE model_profiles SET port = 80 WHERE id = 'bonsai-8k'",
            [],
        );
        assert!(result.is_err());
        let result = conn.execute(
            "UPDATE model_profiles SET ctx_size = 'big' WHERE id = 'bonsai-8k'",
            [],
        );
        assert!(result.is_err());
        let result = conn.execute(
            "UPDATE model_profiles SET cache_type = 'q4_0' WHERE id = 'bonsai-8k'",
            [],
        );
        assert!(result.is_err(), "only measured cache types");
    }

    #[test]
    fn unknown_id_is_none() {
        assert_eq!(get(&db(), "nope").expect("get"), None);
        assert!(get(&db(), "bonsai-16k").expect("get").is_some());
    }
}
