-- Recently closed windows (D167): a window that was not the last, as it was when it began to
-- close, newest first. `position` in closed_window and `window` in closed_tabs are its place in
-- that list, 0 the newest; the store keeps the last 10. Same columns as `window` and `tabs`
-- (written by name, not with SELECT *), and closed_tabs says when its window closed, in
-- milliseconds since 1970. A migration that adds a column to `window` or `tabs` adds it here too.
CREATE TABLE closed_window AS SELECT * FROM window WHERE 0;
CREATE TABLE closed_tabs AS SELECT * FROM tabs WHERE 0;
ALTER TABLE closed_tabs ADD COLUMN closed_at INTEGER NOT NULL DEFAULT 0;
