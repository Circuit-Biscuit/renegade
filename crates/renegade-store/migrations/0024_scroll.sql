-- Scroll position (docs/specs/tabs-and-omnibox.md, Closing is never losing; D147): where a
-- shelved or saved tab's page was scrolled, in CSS pixels, put back once when it loads again.
ALTER TABLE shelf ADD COLUMN scroll_x INTEGER NOT NULL DEFAULT 0;
ALTER TABLE shelf ADD COLUMN scroll_y INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tabs ADD COLUMN scroll_x INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tabs ADD COLUMN scroll_y INTEGER NOT NULL DEFAULT 0;
ALTER TABLE named_session_tab ADD COLUMN scroll_x INTEGER NOT NULL DEFAULT 0;
ALTER TABLE named_session_tab ADD COLUMN scroll_y INTEGER NOT NULL DEFAULT 0;
