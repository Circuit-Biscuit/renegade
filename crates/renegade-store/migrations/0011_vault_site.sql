-- The vault's choices per site that are not secret (docs/specs/site-data-and-vault.md, part 2):
-- "Never for this site" for saving logins. `site` is a registrable domain. The logins themselves
-- are in vault.db, encrypted.
CREATE TABLE vault_site (
    site       TEXT PRIMARY KEY,
    never_save INTEGER NOT NULL
) STRICT;
