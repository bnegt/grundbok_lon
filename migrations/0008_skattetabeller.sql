-- Skatteverkets skattetabeller per år samt jämkning per anställd.
CREATE TABLE IF NOT EXISTS skattetabell_rader (
    ar INTEGER NOT NULL,
    tabellnr INTEGER NOT NULL,
    inkomst_fran_kr INTEGER NOT NULL,
    inkomst_tom_kr INTEGER NOT NULL,
    ar_procent INTEGER NOT NULL DEFAULT 0 CHECK (ar_procent IN (0, 1)),
    kolumn_1 INTEGER NOT NULL,
    kolumn_2 INTEGER NOT NULL,
    kolumn_3 INTEGER NOT NULL,
    kolumn_4 INTEGER NOT NULL,
    kolumn_5 INTEGER NOT NULL,
    kolumn_6 INTEGER NOT NULL,
    PRIMARY KEY (ar, tabellnr, inkomst_fran_kr)
);

CREATE INDEX IF NOT EXISTS idx_skattetabell_uppslag
    ON skattetabell_rader (ar, tabellnr, inkomst_fran_kr, inkomst_tom_kr);

ALTER TABLE anstallda ADD COLUMN skattetabell_nr INTEGER;
ALTER TABLE anstallda ADD COLUMN skattekolumn INTEGER NOT NULL DEFAULT 1 CHECK (skattekolumn BETWEEN 1 AND 6);
ALTER TABLE anstallda ADD COLUMN jamkning_typ TEXT NOT NULL DEFAULT 'ingen' CHECK (jamkning_typ IN ('ingen', 'procent', 'belopp'));
ALTER TABLE anstallda ADD COLUMN jamkning_varde INTEGER NOT NULL DEFAULT 0 CHECK (jamkning_varde >= 0);
