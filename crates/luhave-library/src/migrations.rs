//! Versioned schema migrations, tracked with `PRAGMA user_version`.
//! Each entry is applied in its own transaction. Never edit a released migration;
//! append a new one.

use rusqlite::Connection;

use crate::{LibraryError, Result};

const MIGRATIONS: &[&str] = &[
    // v1 — initial schema
    r#"
    CREATE TABLE games (
        id          INTEGER PRIMARY KEY,
        name        TEXT NOT NULL,
        executable  TEXT NOT NULL UNIQUE COLLATE NOCASE,
        created_at  INTEGER NOT NULL
    );

    CREATE TABLE clips (
        id              INTEGER PRIMARY KEY,
        path            TEXT NOT NULL UNIQUE,
        title           TEXT NOT NULL,
        kind            TEXT NOT NULL CHECK (kind IN ('replay', 'recording', 'export')),
        game_id         INTEGER REFERENCES games(id) ON DELETE SET NULL,
        created_at      INTEGER NOT NULL,
        duration_ms     INTEGER NOT NULL,
        width           INTEGER,
        height          INTEGER,
        fps             REAL,
        video_codec     TEXT,
        encoder         TEXT,
        audio_tracks    INTEGER NOT NULL DEFAULT 0,
        size_bytes      INTEGER NOT NULL,
        favorite        INTEGER NOT NULL DEFAULT 0,
        thumbnail_path  TEXT
    );
    CREATE INDEX clips_created  ON clips (created_at DESC);
    CREATE INDEX clips_game     ON clips (game_id, created_at DESC);
    CREATE INDEX clips_favorite ON clips (favorite, created_at DESC);
    CREATE INDEX clips_size     ON clips (size_bytes DESC);

    CREATE VIRTUAL TABLE clips_fts USING fts5(
        title, content = 'clips', content_rowid = 'id', tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER clips_ai AFTER INSERT ON clips BEGIN
        INSERT INTO clips_fts (rowid, title) VALUES (new.id, new.title);
    END;
    CREATE TRIGGER clips_ad AFTER DELETE ON clips BEGIN
        INSERT INTO clips_fts (clips_fts, rowid, title) VALUES ('delete', old.id, old.title);
    END;
    CREATE TRIGGER clips_au AFTER UPDATE OF title ON clips BEGIN
        INSERT INTO clips_fts (clips_fts, rowid, title) VALUES ('delete', old.id, old.title);
        INSERT INTO clips_fts (rowid, title) VALUES (new.id, new.title);
    END;

    CREATE TABLE screenshots (
        id          INTEGER PRIMARY KEY,
        path        TEXT NOT NULL UNIQUE,
        game_id     INTEGER REFERENCES games(id) ON DELETE SET NULL,
        created_at  INTEGER NOT NULL,
        width       INTEGER NOT NULL,
        height      INTEGER NOT NULL,
        size_bytes  INTEGER NOT NULL,
        favorite    INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX screenshots_created ON screenshots (created_at DESC);
    "#,
];

pub fn migrate(conn: &Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let supported = MIGRATIONS.len() as i64;
    if current > supported {
        return Err(LibraryError::SchemaTooNew {
            found: current,
            supported,
        });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let version = i as i64 + 1;
        conn.execute_batch(&format!(
            "BEGIN;\n{sql}\nPRAGMA user_version = {version};\nCOMMIT;"
        ))
        .inspect_err(|_| {
            let _ = conn.execute_batch("ROLLBACK");
        })?;
        tracing::info!(version, "applied library migration");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_is_idempotent() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap();
        let v: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, MIGRATIONS.len() as i64);
    }

    #[test]
    fn refuses_newer_schema() {
        let c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", 999).unwrap();
        assert!(matches!(
            migrate(&c),
            Err(LibraryError::SchemaTooNew { .. })
        ));
    }
}
