-- Semesterdagar, semestertillägg och semesterersättning (Semesterlagen 1977:480).
ALTER TABLE anstallda ADD COLUMN semesterratt_dagar INTEGER NOT NULL DEFAULT 25;
ALTER TABLE anstallda ADD COLUMN intjanade_semesterdagar INTEGER NOT NULL DEFAULT 25;
ALTER TABLE anstallda ADD COLUMN sparade_semesterdagar INTEGER NOT NULL DEFAULT 0;
ALTER TABLE anstallda ADD COLUMN uttagna_semesterdagar INTEGER NOT NULL DEFAULT 0;

ALTER TABLE lonekorning_rader ADD COLUMN grund_brutto_ore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN semesterdagar INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN semestertillagg_ore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN semesterersattning_dagar INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN semesterersattning_ore INTEGER NOT NULL DEFAULT 0;

-- Fyll i grund_brutto_ore för eventuella befintliga rader.
UPDATE lonekorning_rader SET grund_brutto_ore = brutto_ore WHERE grund_brutto_ore = 0 AND brutto_ore > 0;
