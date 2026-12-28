-- Anställda per företag i Grundbok Lön.
CREATE TABLE IF NOT EXISTS anstallda (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    foretag_id INTEGER NOT NULL,
    namn TEXT NOT NULL,
    personnummer TEXT NOT NULL,
    manadslon_ore INTEGER NOT NULL CHECK (manadslon_ore >= 0),
    skatteavdrag_ore INTEGER NOT NULL CHECK (skatteavdrag_ore >= 0),
    lonekonto INTEGER NOT NULL CHECK (lonekonto IN (7010, 7210, 7220)),
    har_bokford_lon INTEGER NOT NULL DEFAULT 0 CHECK (har_bokford_lon IN (0, 1)),
    avslutad_vid TEXT,
    skapad_vid TEXT NOT NULL DEFAULT (datetime('now')),
    uppdaterad_vid TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (foretag_id, personnummer)
);

CREATE INDEX IF NOT EXISTS idx_anstallda_foretag ON anstallda (foretag_id, avslutad_vid, namn);
