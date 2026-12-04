-- Spaces (D171): named sets of tabs a window switches between. `space` lists them in their
-- order; `persona` is the persona new tabs in the space open as, or NULL (the space is only a
-- name, a symbol and a colour). A window row says which space it shows; a parked space (shown in
-- no window) is a row with `parked` set and no size, its tabs in `tabs` as a window's are. The
-- backup and the closed windows get the same columns in the same order (D163, D167).
CREATE TABLE space (
    id       INTEGER PRIMARY KEY,
    position INTEGER NOT NULL,
    name     TEXT NOT NULL,
    symbol   TEXT NOT NULL,
    colour   TEXT NOT NULL,
    persona  TEXT
) STRICT;
ALTER TABLE window ADD COLUMN space INTEGER;
ALTER TABLE window ADD COLUMN parked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE window_backup ADD COLUMN space INTEGER;
ALTER TABLE window_backup ADD COLUMN parked INTEGER NOT NULL DEFAULT 0;
ALTER TABLE closed_window ADD COLUMN space INTEGER;
ALTER TABLE closed_window ADD COLUMN parked INTEGER NOT NULL DEFAULT 0;
