//! Clip/screenshot metadata library backed by SQLite.
//!
//! The library stores *metadata only*; video files stay where they were recorded.
//! Listing is paginated and index-backed so it stays fast with many thousands of clips.
//! This crate never deletes media files; callers do that after user confirmation.

mod migrations;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("screenshot {0} not found")]
    ScreenshotNotFound(i64),
    #[error("clip {0} not found")]
    ClipNotFound(i64),
    #[error("invalid input: {0}")]
    Invalid(&'static str),
}

pub type Result<T> = std::result::Result<T, LibraryError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    Replay,
    Recording,
    Export,
}

impl ClipKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Replay => "replay",
            Self::Recording => "recording",
            Self::Export => "export",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "replay" => Self::Replay,
            "recording" => Self::Recording,
            "export" => Self::Export,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewScreenshot {
    pub path: PathBuf,
    pub game_id: Option<i64>,
    pub created_at_ms: i64,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Screenshot {
    pub id: i64,
    pub path: PathBuf,
    pub game_name: Option<String>,
    pub created_at_ms: i64,
    pub width: u32,
    pub height: u32,
    pub size_bytes: i64,
}

const SCREENSHOT_SELECT: &str =
    "SELECT s.id, s.path, g.name, s.created_at, s.width, s.height, s.size_bytes
     FROM screenshots s LEFT JOIN games g ON g.id = s.game_id";

fn screenshot_from_row(r: &Row) -> rusqlite::Result<Screenshot> {
    Ok(Screenshot {
        id: r.get(0)?,
        path: PathBuf::from(r.get::<_, String>(1)?),
        game_name: r.get(2)?,
        created_at_ms: r.get(3)?,
        width: r.get(4)?,
        height: r.get(5)?,
        size_bytes: r.get(6)?,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Game {
    pub id: i64,
    pub name: String,
    /// Executable file name, e.g. `cs2.exe` (case-insensitive unique).
    pub executable: String,
}

/// Data needed to register a new clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewClip {
    pub path: PathBuf,
    pub title: String,
    pub kind: ClipKind,
    pub game_id: Option<i64>,
    /// Unix time in milliseconds.
    pub created_at_ms: i64,
    pub duration_ms: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub video_codec: Option<String>,
    pub encoder: Option<String>,
    pub audio_tracks: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: i64,
    pub path: PathBuf,
    pub title: String,
    pub kind: ClipKind,
    pub game_id: Option<i64>,
    pub game_name: Option<String>,
    pub created_at_ms: i64,
    pub duration_ms: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub video_codec: Option<String>,
    pub encoder: Option<String>,
    pub audio_tracks: u32,
    pub size_bytes: u64,
    pub favorite: bool,
    pub thumbnail_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipSort {
    #[default]
    Newest,
    Oldest,
    Largest,
    Longest,
    Title,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipQuery {
    /// Free-text search over titles and game names.
    pub search: Option<String>,
    pub game_id: Option<i64>,
    pub kind: Option<ClipKind>,
    pub favorites_only: bool,
    pub sort: ClipSort,
    pub limit: u32,
    pub offset: u32,
}

impl Default for ClipQuery {
    fn default() -> Self {
        Self {
            search: None,
            game_id: None,
            kind: None,
            favorites_only: false,
            sort: ClipSort::Newest,
            limit: 60,
            offset: 0,
        }
    }
}

/// Maximum page size accepted by [`Library::list_clips`].
pub const MAX_PAGE: u32 = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipPage {
    pub items: Vec<Clip>,
    /// Total matching clips (for pagination).
    pub total: u64,
}

/// Convert free text into a safe FTS5 query: every word becomes a quoted prefix term.
fn fts_query(text: &str) -> Option<String> {
    let terms: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

fn like_pattern(text: &str) -> String {
    let escaped = text
        .trim()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

const CLIP_COLUMNS: &str = "c.id, c.path, c.title, c.kind, c.game_id, g.name, c.created_at, c.duration_ms, \
     c.width, c.height, c.fps, c.video_codec, c.encoder, c.audio_tracks, c.size_bytes, c.favorite, c.thumbnail_path";

fn clip_from_row(r: &Row<'_>) -> rusqlite::Result<Clip> {
    let kind: String = r.get(3)?;
    Ok(Clip {
        id: r.get(0)?,
        path: PathBuf::from(r.get::<_, String>(1)?),
        title: r.get(2)?,
        kind: ClipKind::parse(&kind).unwrap_or(ClipKind::Recording),
        game_id: r.get(4)?,
        game_name: r.get(5)?,
        created_at_ms: r.get(6)?,
        duration_ms: r.get(7)?,
        width: r.get(8)?,
        height: r.get(9)?,
        fps: r.get(10)?,
        video_codec: r.get(11)?,
        encoder: r.get(12)?,
        audio_tracks: r.get(13)?,
        size_bytes: r.get::<_, i64>(14)?.max(0) as u64,
        favorite: r.get(15)?,
        thumbnail_path: r.get::<_, Option<String>>(16)?.map(PathBuf::from),
    })
}

fn path_str(p: &Path) -> Result<&str> {
    p.to_str()
        .ok_or(LibraryError::Invalid("path is not valid Unicode"))
}

pub struct Library {
    conn: Connection,
}

impl Library {
    /// Open (or create) the library database at `path` and apply migrations.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(conn)
    }

    /// In-memory database (tests).
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrations::migrate(&conn)?;
        Ok(Self { conn })
    }

    /// Insert or find a game by executable name; updates the display name if it changed.
    pub fn upsert_game(&self, name: &str, executable: &str, now_ms: i64) -> Result<i64> {
        if name.trim().is_empty() || executable.trim().is_empty() {
            return Err(LibraryError::Invalid(
                "game name and executable are required",
            ));
        }
        self.conn.execute(
            "INSERT INTO games (name, executable, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(executable) DO UPDATE SET name = excluded.name",
            params![name.trim(), executable.trim(), now_ms],
        )?;
        Ok(self.conn.query_row(
            "SELECT id FROM games WHERE executable = ?1",
            [executable.trim()],
            |r| r.get(0),
        )?)
    }

    /// Games that have at least one clip, by name.
    pub fn games_with_clips(&self) -> Result<Vec<Game>> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, name, executable FROM games g
             WHERE EXISTS (SELECT 1 FROM clips c WHERE c.game_id = g.id)
             ORDER BY name COLLATE NOCASE",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Game {
                id: r.get(0)?,
                name: r.get(1)?,
                executable: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_clip(&self, c: &NewClip) -> Result<i64> {
        if c.title.trim().is_empty() {
            return Err(LibraryError::Invalid("clip title is required"));
        }
        self.conn.execute(
            "INSERT INTO clips (path, title, kind, game_id, created_at, duration_ms, width, height, fps,
                                video_codec, encoder, audio_tracks, size_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                path_str(&c.path)?,
                c.title.trim(),
                c.kind.as_str(),
                c.game_id,
                c.created_at_ms,
                c.duration_ms,
                c.width,
                c.height,
                c.fps,
                c.video_codec,
                c.encoder,
                c.audio_tracks,
                i64::try_from(c.size_bytes).map_err(|_| LibraryError::Invalid("file too large"))?,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn clip(&self, id: i64) -> Result<Option<Clip>> {
        let sql = format!(
            "SELECT {CLIP_COLUMNS} FROM clips c LEFT JOIN games g ON g.id = c.game_id WHERE c.id = ?1"
        );
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_row([id], clip_from_row)
            .optional()?)
    }

    /// The clip stored at `path`, if any (paths are unique).
    pub fn clip_by_path(&self, path: &Path) -> Result<Option<Clip>> {
        let sql = format!(
            "SELECT {CLIP_COLUMNS} FROM clips c LEFT JOIN games g ON g.id = c.game_id WHERE c.path = ?1"
        );
        Ok(self
            .conn
            .prepare_cached(&sql)?
            .query_row([path_str(path)?], clip_from_row)
            .optional()?)
    }

    pub fn list_clips(&self, q: &ClipQuery) -> Result<ClipPage> {
        let mut filters: Vec<String> = Vec::new();
        let mut args: Vec<Value> = Vec::new();

        if let Some(text) = q.search.as_deref().filter(|t| !t.trim().is_empty()) {
            let game_like = "c.game_id IN (SELECT id FROM games WHERE name LIKE ? ESCAPE '\\')";
            match fts_query(text) {
                Some(fts) => {
                    filters.push(format!("(c.id IN (SELECT rowid FROM clips_fts WHERE clips_fts MATCH ?) OR {game_like})"));
                    args.push(Value::Text(fts));
                }
                None => filters.push(format!("({game_like})")),
            }
            args.push(Value::Text(like_pattern(text)));
        }
        if let Some(g) = q.game_id {
            filters.push("c.game_id = ?".into());
            args.push(Value::Integer(g));
        }
        if let Some(k) = q.kind {
            filters.push("c.kind = ?".into());
            args.push(Value::Text(k.as_str().into()));
        }
        if q.favorites_only {
            filters.push("c.favorite = 1".into());
        }
        let where_sql = if filters.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", filters.join(" AND "))
        };
        let order = match q.sort {
            ClipSort::Newest => "c.created_at DESC, c.id DESC",
            ClipSort::Oldest => "c.created_at ASC, c.id ASC",
            ClipSort::Largest => "c.size_bytes DESC, c.id DESC",
            ClipSort::Longest => "c.duration_ms DESC, c.id DESC",
            ClipSort::Title => "c.title COLLATE NOCASE ASC, c.id ASC",
        };

        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM clips c {where_sql}"),
            params_from_iter(args.iter()),
            |r| r.get(0),
        )?;

        let limit = q.limit.clamp(1, MAX_PAGE);
        let sql = format!(
            "SELECT {CLIP_COLUMNS} FROM clips c LEFT JOIN games g ON g.id = c.game_id {where_sql}
             ORDER BY {order} LIMIT {limit} OFFSET {}",
            q.offset
        );
        let mut st = self.conn.prepare(&sql)?;
        let items = st
            .query_map(params_from_iter(args.iter()), clip_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ClipPage {
            items,
            total: total.max(0) as u64,
        })
    }

    fn update_one(&self, sql: &str, p: impl rusqlite::Params, id: i64) -> Result<()> {
        match self.conn.execute(sql, p)? {
            0 => Err(LibraryError::ClipNotFound(id)),
            _ => Ok(()),
        }
    }

    pub fn rename_clip(&self, id: i64, title: &str) -> Result<()> {
        if title.trim().is_empty() {
            return Err(LibraryError::Invalid("clip title is required"));
        }
        self.update_one(
            "UPDATE clips SET title = ?1 WHERE id = ?2",
            params![title.trim(), id],
            id,
        )
    }

    pub fn set_favorite(&self, id: i64, favorite: bool) -> Result<()> {
        self.update_one(
            "UPDATE clips SET favorite = ?1 WHERE id = ?2",
            params![favorite, id],
            id,
        )
    }

    pub fn set_thumbnail(&self, id: i64, thumbnail: Option<&Path>) -> Result<()> {
        let t = thumbnail.map(path_str).transpose()?;
        self.update_one(
            "UPDATE clips SET thumbnail_path = ?1 WHERE id = ?2",
            params![t, id],
            id,
        )
    }

    /// `(id, created_at_ms, path)` of every clip that has no thumbnail yet, newest first.
    pub fn clips_without_thumbnail(&self) -> Result<Vec<(i64, i64, PathBuf)>> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, created_at, path FROM clips WHERE thumbnail_path IS NULL
             ORDER BY created_at DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, PathBuf::from(r.get::<_, String>(2)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Update the path after the file was moved/renamed on disk.
    pub fn set_clip_path(&self, id: i64, path: &Path) -> Result<()> {
        self.update_one(
            "UPDATE clips SET path = ?1 WHERE id = ?2",
            params![path_str(path)?, id],
            id,
        )
    }

    /// Remove the metadata record. Does **not** touch the file on disk.
    pub fn remove_clip(&self, id: i64) -> Result<()> {
        self.update_one("DELETE FROM clips WHERE id = ?1", params![id], id)
    }

    pub fn add_screenshot(&self, s: &NewScreenshot) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO screenshots (path, game_id, created_at, width, height, size_bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                path_str(&s.path)?,
                s.game_id,
                s.created_at_ms,
                s.width,
                s.height,
                i64::try_from(s.size_bytes).map_err(|_| LibraryError::Invalid("file too large"))?,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn screenshot(&self, id: i64) -> Result<Option<Screenshot>> {
        Ok(self
            .conn
            .prepare_cached(&format!("{SCREENSHOT_SELECT} WHERE s.id = ?1"))?
            .query_row([id], screenshot_from_row)
            .optional()?)
    }

    /// Newest first, with the total number of screenshots.
    pub fn list_screenshots(&self, limit: u32, offset: u32) -> Result<(Vec<Screenshot>, u64)> {
        let total: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM screenshots", [], |r| r.get(0))?;
        let mut st = self.conn.prepare_cached(&format!(
            "{SCREENSHOT_SELECT} ORDER BY s.created_at DESC, s.id DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let rows = st.query_map([limit, offset], screenshot_from_row)?;
        Ok((rows.collect::<rusqlite::Result<_>>()?, total.max(0) as u64))
    }

    /// Remove the metadata record. Does **not** touch the file on disk.
    pub fn remove_screenshot(&self, id: i64) -> Result<()> {
        match self
            .conn
            .execute("DELETE FROM screenshots WHERE id = ?1", [id])?
        {
            0 => Err(LibraryError::ScreenshotNotFound(id)),
            _ => Ok(()),
        }
    }

    /// Total number of clips and their combined size.
    pub fn stats(&self) -> Result<(u64, u64)> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM clips",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?.max(0) as u64,
                    r.get::<_, i64>(1)?.max(0) as u64,
                ))
            },
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(n: i64, title: &str, game: Option<i64>) -> NewClip {
        NewClip {
            path: PathBuf::from(format!("C:/clips/{n}.mp4")),
            title: title.into(),
            kind: if n % 2 == 0 {
                ClipKind::Replay
            } else {
                ClipKind::Recording
            },
            game_id: game,
            created_at_ms: 1_700_000_000_000 + n * 1000,
            duration_ms: 30_000 + n,
            width: Some(1920),
            height: Some(1080),
            fps: Some(60.0),
            video_codec: Some("h264".into()),
            encoder: Some("h264_nvenc".into()),
            audio_tracks: 2,
            size_bytes: 1_000_000 * n as u64,
        }
    }

    #[test]
    fn crud_and_search() {
        let lib = Library::open_in_memory().unwrap();
        let cs = lib.upsert_game("Counter-Strike 2", "cs2.exe", 0).unwrap();
        assert_eq!(
            lib.upsert_game("CS2", "cs2.exe", 0).unwrap(),
            cs,
            "same exe → same game"
        );
        let val = lib
            .upsert_game("Valorant", "VALORANT-Win64-Shipping.exe", 0)
            .unwrap();

        let a = lib
            .add_clip(&clip(1, "Insane ace on Mirage", Some(cs)))
            .unwrap();
        lib.add_clip(&clip(2, "Clutch 1v3", Some(val))).unwrap();
        lib.add_clip(&clip(3, "Funny moment", None)).unwrap();

        let all = lib.list_clips(&ClipQuery::default()).unwrap();
        assert_eq!(all.total, 3);
        assert_eq!(all.items[0].title, "Funny moment", "newest first");

        let by_title = lib
            .list_clips(&ClipQuery {
                search: Some("mira".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_title.items.len(), 1);
        assert_eq!(by_title.items[0].id, a);
        assert_eq!(by_title.items[0].game_name.as_deref(), Some("CS2"));

        let by_game_name = lib
            .list_clips(&ClipQuery {
                search: Some("valorant".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_game_name.total, 1);

        // Hostile search input must not break the query.
        for s in ["\"", "a\" OR 1=1 --", "%_\\", "*", "NEAR(", "  "] {
            lib.list_clips(&ClipQuery {
                search: Some(s.into()),
                ..Default::default()
            })
            .unwrap();
        }

        lib.rename_clip(a, "Ace").unwrap();
        assert_eq!(
            lib.list_clips(&ClipQuery {
                search: Some("mirage".into()),
                ..Default::default()
            })
            .unwrap()
            .total,
            0
        );
        assert_eq!(
            lib.list_clips(&ClipQuery {
                search: Some("ace".into()),
                ..Default::default()
            })
            .unwrap()
            .total,
            1
        );

        lib.set_favorite(a, true).unwrap();
        let favs = lib
            .list_clips(&ClipQuery {
                favorites_only: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(favs.total, 1);

        lib.remove_clip(a).unwrap();
        assert!(lib.clip(a).unwrap().is_none());
        assert!(matches!(
            lib.remove_clip(a),
            Err(LibraryError::ClipNotFound(_))
        ));
        assert_eq!(
            lib.list_clips(&ClipQuery {
                search: Some("ace".into()),
                ..Default::default()
            })
            .unwrap()
            .total,
            0,
            "FTS row removed"
        );
    }

    #[test]
    fn filters_sort_and_paginate() {
        let lib = Library::open_in_memory().unwrap();
        let g = lib.upsert_game("Apex Legends", "r5apex.exe", 0).unwrap();
        for n in 1..=25 {
            lib.add_clip(&clip(
                n,
                &format!("Clip {n}"),
                if n <= 10 { Some(g) } else { None },
            ))
            .unwrap();
        }
        let page = lib
            .list_clips(&ClipQuery {
                limit: 10,
                offset: 20,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.total, 25);
        assert_eq!(page.items.len(), 5);

        let game = lib
            .list_clips(&ClipQuery {
                game_id: Some(g),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(game.total, 10);

        let replays = lib
            .list_clips(&ClipQuery {
                kind: Some(ClipKind::Replay),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(replays.total, 12);

        let largest = lib
            .list_clips(&ClipQuery {
                sort: ClipSort::Largest,
                limit: 1,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(largest.items[0].size_bytes, 25_000_000);
        let oldest = lib
            .list_clips(&ClipQuery {
                sort: ClipSort::Oldest,
                limit: 1,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(oldest.items[0].title, "Clip 1");

        assert_eq!(lib.stats().unwrap().0, 25);
    }

    #[test]
    fn duplicate_path_rejected() {
        let lib = Library::open_in_memory().unwrap();
        lib.add_clip(&clip(1, "a", None)).unwrap();
        assert!(
            lib.clip_by_path(Path::new("C:/clips/1.mp4"))
                .unwrap()
                .is_some()
        );
        assert!(
            lib.clip_by_path(Path::new("C:/clips/2.mp4"))
                .unwrap()
                .is_none()
        );
        assert!(lib.add_clip(&clip(1, "b", None)).is_err());
    }

    #[test]
    fn lists_clips_that_still_need_a_thumbnail() {
        let lib = Library::open_in_memory().unwrap();
        let a = lib.add_clip(&clip(1, "a", None)).unwrap();
        let b = lib.add_clip(&clip(2, "b", None)).unwrap();
        let ids = || -> Vec<i64> {
            let v = lib.clips_without_thumbnail().unwrap();
            v.into_iter().map(|c| c.0).collect()
        };
        assert_eq!(ids(), [b, a]);
        lib.set_thumbnail(b, Some(Path::new("t.jpg"))).unwrap();
        assert_eq!(ids(), [a]);
    }

    #[test]
    fn persists_on_disk_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("lib.sqlite3");
        {
            let lib = Library::open(&db).unwrap();
            lib.add_clip(&clip(1, "persisted", None)).unwrap();
        }
        let lib = Library::open(&db).unwrap();
        assert_eq!(lib.stats().unwrap().0, 1);
    }

    #[test]
    fn thousands_of_clips_query_fast() {
        let lib = Library::open_in_memory().unwrap();
        lib.conn.execute_batch("BEGIN").unwrap();
        for n in 1..=5000 {
            lib.add_clip(&clip(n, &format!("Round {n} highlight"), None))
                .unwrap();
        }
        lib.conn.execute_batch("COMMIT").unwrap();
        let t = std::time::Instant::now();
        let p = lib
            .list_clips(&ClipQuery {
                search: Some("highlight".into()),
                limit: 60,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(p.total, 5000);
        assert_eq!(p.items.len(), 60);
        assert!(
            t.elapsed() < std::time::Duration::from_millis(500),
            "{:?}",
            t.elapsed()
        );
    }

    #[test]
    fn screenshots_add_list_remove() {
        let lib = Library::open_in_memory().unwrap();
        let game = lib.upsert_game("Game", "game.exe", 1).unwrap();
        for n in 0..5 {
            lib.add_screenshot(&NewScreenshot {
                path: format!("C:/shots/{n}.png").into(),
                game_id: (n == 4).then_some(game),
                created_at_ms: n,
                width: 1920,
                height: 1080,
                size_bytes: 10,
            })
            .unwrap();
        }
        let (page, total) = lib.list_screenshots(2, 0).unwrap();
        assert_eq!((page.len(), total), (2, 5));
        assert_eq!(page[0].path, PathBuf::from("C:/shots/4.png"));
        assert_eq!(page[0].game_name.as_deref(), Some("Game"));
        assert_eq!(page[1].game_name, None);
        assert_eq!(lib.list_screenshots(10, 4).unwrap().0.len(), 1);
        lib.remove_screenshot(page[0].id).unwrap();
        assert!(lib.screenshot(page[0].id).unwrap().is_none());
        assert!(lib.remove_screenshot(page[0].id).is_err());
        assert_eq!(lib.list_screenshots(10, 0).unwrap().1, 4);
        assert_eq!(lib.stats().unwrap().0, 0, "screenshots are not clips");
    }
}
