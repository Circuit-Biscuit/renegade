-- The shelf (docs/specs/tabs-and-omnibox.md, Closing is never losing): tabs closed by the user,
-- newest last. `trail` is the name of the trail the tab was in, for grouping; `shelved_at` is in
-- milliseconds since 1970. Items expire with the history's keeping period.
CREATE TABLE shelf (
    id         INTEGER PRIMARY KEY,
    url        TEXT NOT NULL,
    title      TEXT NOT NULL,
    persona    TEXT NOT NULL,
    trail      TEXT,
    shelved_at INTEGER NOT NULL
) STRICT;
