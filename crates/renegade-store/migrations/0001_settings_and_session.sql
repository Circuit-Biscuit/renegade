-- Settings: one typed value per key, stored as text (see Value in src/lib.rs).
CREATE TABLE settings (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) STRICT;

-- The window's last normal (not maximized) position and size, in screen DIP. One window for now.
CREATE TABLE window (
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    x         INTEGER NOT NULL,
    y         INTEGER NOT NULL,
    width     INTEGER NOT NULL,
    height    INTEGER NOT NULL,
    maximized INTEGER NOT NULL
) STRICT;

-- The open tabs, in order. A persona column joins them in M3.
CREATE TABLE tabs (
    position INTEGER PRIMARY KEY,
    url      TEXT NOT NULL,
    title    TEXT NOT NULL,
    active   INTEGER NOT NULL
) STRICT;
