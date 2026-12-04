-- Shield's choices for a site (docs/specs/shield.md, Data): `site` is a registrable domain.
-- More columns come with the features that need them.
CREATE TABLE shield_site (
    site   TEXT PRIMARY KEY NOT NULL,
    paused INTEGER NOT NULL
) STRICT;
