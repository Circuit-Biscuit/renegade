-- Personas (docs/specs/personas.md, Data). `id` is also the name of the persona's Chromium profile
-- directory, `engine/<id>/`. `character_json` is what the persona tells sites about who it is, as
-- drawn from the identity pack when it was made. `seed` is the secret its fingerprint answers are
-- derived from (32 bytes). Burners live in memory and are never written here.
CREATE TABLE persona (
    id             TEXT PRIMARY KEY NOT NULL,
    label          TEXT NOT NULL,
    colour         TEXT NOT NULL,
    glyph          TEXT NOT NULL,
    character_json TEXT NOT NULL,
    seed           BLOB NOT NULL
) STRICT;
