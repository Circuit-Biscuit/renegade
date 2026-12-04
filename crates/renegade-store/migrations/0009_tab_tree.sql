-- The tabs' tree (docs/specs/tabs-and-omnibox.md, Structure: trails): `parent` is the position of
-- the tab it was opened from, earlier in the list (none for a trail's root); `pinned` tabs lead the
-- list; `trail` is the name the user gave the trail a root tab starts.
ALTER TABLE tabs ADD COLUMN parent INTEGER;
ALTER TABLE tabs ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tabs ADD COLUMN trail TEXT;
