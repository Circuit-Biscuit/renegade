-- Sessions the user saved (docs/specs/tabs-and-omnibox.md, Sessions): a name and its tabs, in
-- order. `parent` is the position of the tab's parent in the same session. `created` is in
-- milliseconds since 1970. Not the window's own session (`tabs`, `window`), saved continuously.
CREATE TABLE named_session (
    id      INTEGER PRIMARY KEY,
    name    TEXT NOT NULL,
    created INTEGER NOT NULL
) STRICT;

CREATE TABLE named_session_tab (
    session_id INTEGER NOT NULL REFERENCES named_session (id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    url        TEXT NOT NULL,
    title      TEXT NOT NULL,
    persona    TEXT NOT NULL,
    parent     INTEGER,
    PRIMARY KEY (session_id, position)
) STRICT;
