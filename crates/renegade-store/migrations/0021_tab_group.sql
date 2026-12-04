-- Manual tab groups (docs/specs/tabs-and-omnibox.md, Structure: trails; D136). A group's tabs
-- follow one another; each carries the group's id (unique in the saved list), name and colour.
ALTER TABLE tabs ADD COLUMN group_id INTEGER;
ALTER TABLE tabs ADD COLUMN group_name TEXT;
ALTER TABLE tabs ADD COLUMN group_colour TEXT;
