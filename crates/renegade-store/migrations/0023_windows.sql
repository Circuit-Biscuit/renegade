-- Several windows (D140): one row per window, by its place in the session, with its last normal
-- position and size in screen DIP; each tab says which window it is in. The one window saved
-- before is window 0.
CREATE TABLE window_new (
    position  INTEGER PRIMARY KEY,
    x         INTEGER NOT NULL,
    y         INTEGER NOT NULL,
    width     INTEGER NOT NULL,
    height    INTEGER NOT NULL,
    maximized INTEGER NOT NULL
) STRICT;
INSERT INTO window_new (position, x, y, width, height, maximized)
    SELECT 0, x, y, width, height, maximized FROM window;
DROP TABLE window;
ALTER TABLE window_new RENAME TO window;
ALTER TABLE tabs ADD COLUMN window INTEGER NOT NULL DEFAULT 0;
