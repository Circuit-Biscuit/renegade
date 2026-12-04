-- The account each persona is signed in as on a site (docs/specs/personas.md, Part 3), as last
-- read from the site's pages: `site` is a registrable domain, `last_seen` milliseconds since
-- 1970. More columns (truth mode) come with the features that need them. Burners' accounts are
-- never written here.
CREATE TABLE persona_site (
    persona   TEXT NOT NULL,
    site      TEXT NOT NULL,
    account   TEXT NOT NULL,
    last_seen INTEGER NOT NULL,
    PRIMARY KEY (persona, site)
) STRICT;
