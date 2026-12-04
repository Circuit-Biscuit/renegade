-- Site icons (docs/specs/tabs-and-omnibox.md, Tab icons; D159): the last icon each host's pages
-- showed, as PNG, so a tab not loaded yet (restored, resumed, imported) shows it. Part of the
-- history: an icon goes when no history of its site is left (`site`, as `destination.site`).
CREATE TABLE favicon (
    host TEXT PRIMARY KEY,
    site TEXT NOT NULL,
    png  BLOB NOT NULL
) STRICT;
