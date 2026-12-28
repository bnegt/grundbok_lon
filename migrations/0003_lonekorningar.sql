-- Månatliga lönekörningar och rader per anställd.
CREATE TABLE IF NOT EXISTS lonekorningar (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    foretag_id INTEGER NOT NULL,
    ar INTEGER NOT NULL CHECK (ar >= 2000 AND ar <= 2100),
    manad INTEGER NOT NULL CHECK (manad >= 1 AND manad <= 12),
    utbetalningsdag TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'utkast' CHECK (status IN ('utkast', 'granskad', 'bokford')),
    rattad INTEGER NOT NULL DEFAULT 0 CHECK (rattad IN (0, 1)),
    verifikation_id INTEGER,
    verifikation_nummer TEXT,
    skatt_verifikation_id INTEGER,
    skapad_vid TEXT NOT NULL DEFAULT (datetime('now')),
    uppdaterad_vid TEXT NOT NULL DEFAULT (datetime('now')),
    bokford_vid TEXT
);

-- Högst en aktiv (ej rättad) lönekörning per företag och månad.
CREATE UNIQUE INDEX IF NOT EXISTS idx_lonekorningar_aktiv_manad
    ON lonekorningar (foretag_id, ar, manad)
    WHERE rattad = 0;

CREATE INDEX IF NOT EXISTS idx_lonekorningar_foretag
    ON lonekorningar (foretag_id, ar DESC, manad DESC, id DESC);

CREATE TABLE IF NOT EXISTS lonekorning_rader (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    korning_id INTEGER NOT NULL REFERENCES lonekorningar(id) ON DELETE CASCADE,
    anstalld_id INTEGER NOT NULL REFERENCES anstallda(id),
    anstalld_namn TEXT NOT NULL,
    personnummer TEXT NOT NULL,
    fodelsear INTEGER NOT NULL,
    lonekonto INTEGER NOT NULL CHECK (lonekonto IN (7010, 7210, 7220)),
    brutto_ore INTEGER NOT NULL CHECK (brutto_ore >= 0),
    skatt_ore INTEGER NOT NULL CHECK (skatt_ore >= 0),
    arbetsgivaravgift_ore INTEGER NOT NULL CHECK (arbetsgivaravgift_ore >= 0),
    netto_ore INTEGER NOT NULL,
    avgift_text TEXT NOT NULL,
    UNIQUE (korning_id, anstalld_id)
);

CREATE INDEX IF NOT EXISTS idx_lonekorning_rader_korning
    ON lonekorning_rader (korning_id, id ASC);
