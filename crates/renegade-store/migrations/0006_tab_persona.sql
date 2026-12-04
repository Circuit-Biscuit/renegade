-- Each tab's persona (docs/specs/personas.md, Part 2). Tabs saved before personas existed all
-- used the jar every tab shared, `engine/tabs/`: the first persona's, whose id is `tabs`.
ALTER TABLE tabs ADD COLUMN persona TEXT NOT NULL DEFAULT 'tabs';
