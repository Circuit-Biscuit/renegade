-- A persona's symbol (docs/specs/personas.md, Managing personas; D158): one emoji or symbol the
-- user picks, shown before each of its tabs. Empty: none, the colour stripe alone.
ALTER TABLE persona ADD COLUMN symbol TEXT NOT NULL DEFAULT '';
