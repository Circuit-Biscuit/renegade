-- Bounce tracking (docs/specs/personas.md, "Bounce tracking"; D49): per persona and site, when
-- the user last touched one of its pages (a click or a key), and when a tab last passed through
-- it without that, with the origin it passed through. Milliseconds since 1970; 0: never.
-- A site passed through and not touched since is cleared after the grace period, and its
-- `bounced` set back to 0. Burners' are never written here.
CREATE TABLE bounce (
    persona TEXT NOT NULL,
    site    TEXT NOT NULL,
    touched INTEGER NOT NULL DEFAULT 0,
    bounced INTEGER NOT NULL DEFAULT 0,
    origin  TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (persona, site)
) STRICT;
