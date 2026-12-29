-- Förmåner (bil, kost, friskvård m.m.), avgiftsunderlag och AGI-rutor (012, 013, 042).
ALTER TABLE lonekorning_rader ADD COLUMN skattepliktig_forman_ore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN bilforman_ore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN ovrig_forman_ore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN har_kostforman INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS lonekorning_formaner (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    korning_rad_id INTEGER NOT NULL REFERENCES lonekorning_rader(id) ON DELETE CASCADE,
    typ TEXT NOT NULL CHECK (typ IN ('bil', 'kost', 'friskvard', 'ovrig_skattepliktig')),
    beskrivning TEXT NOT NULL,
    belopp_ore INTEGER NOT NULL CHECK (belopp_ore >= 0),
    skattepliktig INTEGER NOT NULL CHECK (skattepliktig IN (0, 1)),
    agi_ruta TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_lonekorning_formaner_rad
    ON lonekorning_formaner (korning_rad_id, id ASC);
