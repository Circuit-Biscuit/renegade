-- The persona each visit was made in (docs/specs/tabs-and-omnibox.md, The list: Accounts), for
-- the address bar's row per persona. Visits kept from before were made in the first persona,
-- `tabs`, the only one until M3 and the one that kept the logins.
ALTER TABLE visit ADD COLUMN persona TEXT NOT NULL DEFAULT 'tabs';
