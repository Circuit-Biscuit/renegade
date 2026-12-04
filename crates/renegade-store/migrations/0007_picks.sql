-- What the address bar learned (docs/specs/tabs-and-omnibox.md, Score). A pick is a destination
-- chosen after typing `prefix` (lower case, accents taken off), its score as it stood at `last_ts`
-- (a 90-day half-life). A demotion counts the times a destination shown first for `prefix` was
-- passed over for a lower row; from the third it is demoted for that input. Both go with their
-- destination when it is deleted (history retention, Forget site).
CREATE TABLE pick (
    prefix         TEXT NOT NULL,
    destination_id INTEGER NOT NULL REFERENCES destination (id) ON DELETE CASCADE,
    score          REAL NOT NULL,
    last_ts        INTEGER NOT NULL,
    PRIMARY KEY (prefix, destination_id)
) STRICT;

CREATE TABLE demote (
    prefix         TEXT NOT NULL,
    destination_id INTEGER NOT NULL REFERENCES destination (id) ON DELETE CASCADE,
    count          INTEGER NOT NULL,
    PRIMARY KEY (prefix, destination_id)
) STRICT;
