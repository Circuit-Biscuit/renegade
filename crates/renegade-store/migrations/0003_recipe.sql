-- Recipes (docs/specs/recipes.md, Store): each version as validated, the last five per site and
-- origin kept for rollback. `json` is the recipe; the other columns repeat its fields for queries.
-- The verifier's columns (last applied, last passed, fail count) come with the verifier.
CREATE TABLE recipe (
    id      TEXT PRIMARY KEY NOT NULL,
    site    TEXT NOT NULL,
    origin  TEXT NOT NULL,
    version INTEGER NOT NULL,
    json    TEXT NOT NULL,
    enabled INTEGER NOT NULL
) STRICT;
CREATE INDEX recipe_site ON recipe (site, origin, version);
