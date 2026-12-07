-- Clips that are online. The video is in R2 as clips/<id>.mp4, the picture as clips/<id>.jpg.
CREATE TABLE IF NOT EXISTS clips (
  id          TEXT PRIMARY KEY,
  created_at  INTEGER NOT NULL,          -- seconds since 1970
  expires_at  INTEGER NOT NULL,
  size        INTEGER NOT NULL,          -- bytes of the video
  width       INTEGER,                   -- picture size, as Luhave reported it (for link previews)
  height      INTEGER,
  has_thumb   INTEGER NOT NULL DEFAULT 0,
  delete_hash TEXT NOT NULL,             -- SHA-256 of the delete key that only the uploader has
  uploader    TEXT NOT NULL,             -- scrambled IP address, for the upload limit
  reports     INTEGER NOT NULL DEFAULT 0,
  hidden      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS clips_uploader ON clips (uploader, created_at);
CREATE INDEX IF NOT EXISTS clips_expires ON clips (expires_at);

-- One report per person and clip.
CREATE TABLE IF NOT EXISTS reports (
  clip_id    TEXT NOT NULL,
  reporter   TEXT NOT NULL,              -- scrambled IP address
  created_at INTEGER NOT NULL,
  PRIMARY KEY (clip_id, reporter)
);

-- When uploads happened (for the daily limit of everyone together); older than 2 days are deleted.
CREATE TABLE IF NOT EXISTS uploads (
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS uploads_at ON uploads (at);
