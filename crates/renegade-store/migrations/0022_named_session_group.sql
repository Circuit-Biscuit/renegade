-- Sessions of a selection, a group or a whole window (docs/specs/tabs-and-omnibox.md, Sessions;
-- D137): each saved tab keeps the name the user gave its trail and its manual group (id, unique
-- within the session, name and colour), as the window's own tabs do since 0021.
ALTER TABLE named_session_tab ADD COLUMN trail TEXT;
ALTER TABLE named_session_tab ADD COLUMN group_id INTEGER;
ALTER TABLE named_session_tab ADD COLUMN group_name TEXT;
ALTER TABLE named_session_tab ADD COLUMN group_colour TEXT;
