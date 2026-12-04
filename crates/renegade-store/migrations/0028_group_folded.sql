-- A manual group folded to its chip or line (D164), so it comes back folded. `tabs_backup` keeps
-- the same columns as `tabs` (0027).
ALTER TABLE tabs ADD COLUMN group_folded INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tabs_backup ADD COLUMN group_folded INTEGER NOT NULL DEFAULT 0;
