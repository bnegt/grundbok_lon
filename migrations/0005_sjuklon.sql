-- Sjuklön, karensavdrag och underlag per dag enligt Sjuklönelagen (1991:1047).
ALTER TABLE lonekorning_rader ADD COLUMN sjukavdrag_ore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN sjuklon_ore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE lonekorning_rader ADD COLUMN karensavdrag_ore INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS sjukfranvaro_dagar (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    korning_rad_id INTEGER NOT NULL REFERENCES lonekorning_rader(id) ON DELETE CASCADE,
    datum TEXT NOT NULL,
    timmar_hundradelar INTEGER NOT NULL CHECK (timmar_hundradelar > 0),
    dag_i_sjukperiod INTEGER NOT NULL CHECK (dag_i_sjukperiod >= 1),
    sjukavdrag_ore INTEGER NOT NULL CHECK (sjukavdrag_ore >= 0),
    sjuklon_ore INTEGER NOT NULL CHECK (sjuklon_ore >= 0),
    UNIQUE (korning_rad_id, datum)
);

CREATE INDEX IF NOT EXISTS idx_sjukfranvaro_rad
    ON sjukfranvaro_dagar (korning_rad_id, datum ASC);
