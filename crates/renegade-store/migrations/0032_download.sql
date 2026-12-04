-- The downloads list (docs/specs/downloads.md, D172): every download of a persona that is not a
-- burner, newest by `started_at`. Times are milliseconds since 1970; `size` is in bytes (what
-- arrived, for one that did not finish). `site` is the site of the page it came from; `state` is
-- in_progress, done, failed, cancelled or removed (taken off the list, the file kept). Rows are
-- pruned 90 days after they began; the file itself is never touched.
CREATE TABLE download (
    id         INTEGER PRIMARY KEY,
    url        TEXT NOT NULL,
    name       TEXT NOT NULL,
    path       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    mime       TEXT NOT NULL,
    site       TEXT NOT NULL,
    persona    TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at   INTEGER,
    state      TEXT NOT NULL
) STRICT;
CREATE INDEX download_started ON download (started_at);
