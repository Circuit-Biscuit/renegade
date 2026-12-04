-- Vectors of the history's pages, for search by meaning in the address bar (docs/specs/ai.md,
-- Data; D82): `vector` is little-endian 32-bit floats, made by `model` from the page's title
-- and address. Kept for one model at a time; a page the history forgets loses its vector.
CREATE TABLE embedding (
    url    TEXT NOT NULL,
    model  TEXT NOT NULL,
    vector BLOB NOT NULL,
    PRIMARY KEY (url, model)
) STRICT;
