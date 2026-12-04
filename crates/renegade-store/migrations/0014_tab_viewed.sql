-- When each saved tab was last viewed (docs/specs/tabs-and-omnibox.md, Tabs age), in milliseconds
-- since 1970. 0 for tabs saved before: unknown, taken as the moment they come back.
ALTER TABLE tabs ADD COLUMN last_viewed INTEGER NOT NULL DEFAULT 0;
