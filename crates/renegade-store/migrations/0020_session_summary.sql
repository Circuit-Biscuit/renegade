-- A saved session's "where you left off" (docs/specs/tabs-and-omnibox.md, Triage, With AI):
-- one line the model wrote from its tabs' titles and addresses, empty until then or without AI.
ALTER TABLE named_session ADD COLUMN summary TEXT NOT NULL DEFAULT '';
