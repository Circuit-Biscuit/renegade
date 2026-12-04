-- Each window's monitor and its own layout (D165): the whole rectangle of the monitor it was on,
-- in screen DIP, to come back on it; its tabs along the top (1) or down the side (0); its
-- sidebar's width in DIP. NULL: not known (saved before), the default. The backup gets the same
-- columns in the same order (D163).
ALTER TABLE window ADD COLUMN screen_x INTEGER;
ALTER TABLE window ADD COLUMN screen_y INTEGER;
ALTER TABLE window ADD COLUMN screen_width INTEGER;
ALTER TABLE window ADD COLUMN screen_height INTEGER;
ALTER TABLE window ADD COLUMN strip INTEGER;
ALTER TABLE window ADD COLUMN sidebar_width INTEGER;
ALTER TABLE window_backup ADD COLUMN screen_x INTEGER;
ALTER TABLE window_backup ADD COLUMN screen_y INTEGER;
ALTER TABLE window_backup ADD COLUMN screen_width INTEGER;
ALTER TABLE window_backup ADD COLUMN screen_height INTEGER;
ALTER TABLE window_backup ADD COLUMN strip INTEGER;
ALTER TABLE window_backup ADD COLUMN sidebar_width INTEGER;
