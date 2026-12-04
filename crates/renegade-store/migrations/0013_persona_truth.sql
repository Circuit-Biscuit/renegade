-- Truth mode (docs/specs/personas.md, "Truth mode"): the sites a persona tells the truth, and
-- how much of it: `hardware`, `location` or `everything`. `site` is a registrable domain. Only
-- the user sets a row; burners' are never written here.
CREATE TABLE persona_truth (
    persona TEXT NOT NULL,
    site    TEXT NOT NULL,
    scope   TEXT NOT NULL CHECK (scope IN ('hardware', 'location', 'everything')),
    PRIMARY KEY (persona, site)
) STRICT;
