-- The session as it was before a save emptied it (D163): the last window's tabs closed, by hand
-- or by a bug. A start that finds the session empty opens this one. Same columns as `window` and
-- `tabs`, in the same order: a migration that adds a column to one adds it here too.
CREATE TABLE window_backup AS SELECT * FROM window WHERE 0;
CREATE TABLE tabs_backup AS SELECT * FROM tabs WHERE 0;
