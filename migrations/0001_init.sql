-- Grundtabell för inställningar per företag i Grundbok Lön.
CREATE TABLE IF NOT EXISTS foretag_installningar (
    foretag_id INTEGER NOT NULL,
    nyckel TEXT NOT NULL,
    varde TEXT NOT NULL,
    uppdaterad_vid TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (foretag_id, nyckel)
);
