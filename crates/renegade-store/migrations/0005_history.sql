-- History (docs/specs/tabs-and-omnibox.md, Data): the places the user goes (destinations), the
-- pages in them, and every visit. A destination's habit is kept in its row, as it stood at
-- `habit_ts` (milliseconds since 1970), with how many visits counted towards it, so the address
-- bar never adds up visits. A persona column joins `visit` in M3.
CREATE TABLE destination (
    id       INTEGER PRIMARY KEY,
    prefix   TEXT NOT NULL UNIQUE,
    name     TEXT NOT NULL,
    site     TEXT NOT NULL,
    habit    REAL NOT NULL,
    habit_ts INTEGER NOT NULL,
    visits   INTEGER NOT NULL
) STRICT;

CREATE TABLE url (
    id             INTEGER PRIMARY KEY,
    url            TEXT NOT NULL UNIQUE,
    title          TEXT NOT NULL,
    destination_id INTEGER NOT NULL REFERENCES destination (id)
) STRICT;

CREATE TABLE visit (
    id       INTEGER PRIMARY KEY,
    url_id   INTEGER NOT NULL REFERENCES url (id),
    ts       INTEGER NOT NULL,
    kind     TEXT NOT NULL,
    dwell_ms INTEGER NOT NULL
) STRICT;
CREATE INDEX visit_url ON visit (url_id, ts);
