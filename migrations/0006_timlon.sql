-- Timlön: arbetade timmar per månad och separat redovisad semesterersättning (minst 12 %).
ALTER TABLE anstallda ADD COLUMN loneform TEXT NOT NULL DEFAULT 'manad' CHECK (loneform IN ('manad', 'timme'));
ALTER TABLE anstallda ADD COLUMN timlon_ore INTEGER NOT NULL DEFAULT 0 CHECK (timlon_ore >= 0);

ALTER TABLE lonekorning_rader ADD COLUMN loneform TEXT NOT NULL DEFAULT 'manad' CHECK (loneform IN ('manad', 'timme'));
ALTER TABLE lonekorning_rader ADD COLUMN timlon_ore INTEGER NOT NULL DEFAULT 0 CHECK (timlon_ore >= 0);
ALTER TABLE lonekorning_rader ADD COLUMN arbetade_timmar_hundradelar INTEGER NOT NULL DEFAULT 0 CHECK (arbetade_timmar_hundradelar >= 0);
