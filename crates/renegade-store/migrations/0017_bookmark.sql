-- Bookmarks (docs/specs/tabs-and-omnibox.md, Bookmarks): pages the user kept, for every persona.
-- `folder` is the path of folders it is in, joined with " / " (empty for none: imported bookmarks
-- keep theirs). `added` is in milliseconds since 1970.
CREATE TABLE bookmark (
    id     INTEGER PRIMARY KEY,
    url    TEXT NOT NULL,
    title  TEXT NOT NULL,
    folder TEXT NOT NULL,
    added  INTEGER NOT NULL
) STRICT;
