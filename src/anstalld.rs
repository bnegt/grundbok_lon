//! Domänmodell och databasoperationer för anställda.

use std::fmt;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::personnummer::Personnummer;

/// Tillåtna lönekonton i BAS-kontoplanen för aktiebolag.
pub const TILLATNA_LONEKONTON: [i32; 3] = [7010, 7210, 7220];

/// Domänfel vid hantering av anställda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnstalldFel {
    Validering(String),
    HittadesInte,
    Konflikt(String),
    Databas(String),
}

impl fmt::Display for AnstalldFel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validering(m) | Self::Konflikt(m) | Self::Databas(m) => f.write_str(m),
            Self::HittadesInte => f.write_str("Den anställde hittades inte"),
        }
    }
}

impl std::error::Error for AnstalldFel {}

/// En anställd i ett företag.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Anstalld {
    pub id: i64,
    pub foretag_id: i64,
    pub namn: String,
    pub personnummer: Personnummer,
    /// Månadslön i ören (heltal).
    pub manadslon_ore: i64,
    /// Manuellt angivet skatteavdrag i ören (heltal, jämna kronor).
    pub skatteavdrag_ore: i64,
    /// Lönekonto i bokföringen: 7010, 7210 eller 7220.
    pub lonekonto: i32,
    /// Sant om den anställde har minst en bokförd lönekörning (kan då bara avslutas, inte tas bort).
    pub har_bokford_lon: bool,
    /// Tidpunkt när anställningen avslutades (`None` = aktiv).
    pub avslutad_vid: Option<String>,
    pub semesterratt_dagar: i32,
    pub intjanade_semesterdagar: i32,
    pub sparade_semesterdagar: i32,
    pub uttagna_semesterdagar: i32,
    pub loneform: String,
    pub timlon_ore: i64,
    pub skattetabell_nr: Option<i32>,
    pub skattekolumn: i32,
    pub jamkning_typ: String,
    pub jamkning_varde: i64,
    pub skapad_vid: String,
    pub uppdaterad_vid: String,
}

impl fmt::Debug for Anstalld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Anstalld")
            .field("id", &self.id)
            .field("foretag_id", &self.foretag_id)
            .field("namn", &self.namn)
            .field("personnummer", &self.personnummer)
            .field("manadslon_ore", &self.manadslon_ore)
            .field("skatteavdrag_ore", &self.skatteavdrag_ore)
            .field("lonekonto", &self.lonekonto)
            .field("har_bokford_lon", &self.har_bokford_lon)
            .field("avslutad_vid", &self.avslutad_vid)
            .finish()
    }
}

impl Anstalld {
    pub fn ar_aktiv(&self) -> bool {
        self.avslutad_vid.is_none()
    }

    pub fn manadslon_kr(&self) -> i64 {
        self.manadslon_ore / 100
    }

    pub fn skatteavdrag_kr(&self) -> i64 {
        self.skatteavdrag_ore / 100
    }

    pub fn kvarvarande_semesterdagar(&self) -> i32 {
        (self.intjanade_semesterdagar + self.sparade_semesterdagar - self.uttagna_semesterdagar)
            .max(0)
    }
}

/// Indata för att lägga till eller ändra en anställd.
#[derive(Clone, Deserialize)]
pub struct AnstalldInmatning {
    pub namn: String,
    pub personnummer: String,
    /// Månadslön i hela kronor.
    pub manadslon_kr: i64,
    /// Skatteavdrag i hela kronor (anges för hand).
    pub skatteavdrag_kr: i64,
    /// Lönekonto i bokföringen: 7010, 7210 eller 7220.
    pub lonekonto: i32,
}

struct ValideradInmatning {
    namn: String,
    personnummer: Personnummer,
    manadslon_ore: i64,
    skatteavdrag_ore: i64,
    lonekonto: i32,
}

fn validera_inmatning(inmatning: &AnstalldInmatning) -> Result<ValideradInmatning, AnstalldFel> {
    let namn = inmatning.namn.trim().to_string();
    if namn.is_empty() {
        return Err(AnstalldFel::Validering("Namn måste anges".into()));
    }
    if namn.chars().count() > 200 {
        return Err(AnstalldFel::Validering("Namnet är för långt".into()));
    }

    let personnummer = Personnummer::parsa(&inmatning.personnummer)
        .map_err(|e| AnstalldFel::Validering(e.to_string()))?;

    if inmatning.manadslon_kr < 0 {
        return Err(AnstalldFel::Validering(
            "Månadslön kan inte vara negativ".into(),
        ));
    }
    if inmatning.skatteavdrag_kr < 0 {
        return Err(AnstalldFel::Validering(
            "Skatteavdrag kan inte vara negativt".into(),
        ));
    }
    if inmatning.skatteavdrag_kr > inmatning.manadslon_kr {
        return Err(AnstalldFel::Validering(
            "Skatteavdraget kan inte vara större än månadslönen".into(),
        ));
    }
    if !TILLATNA_LONEKONTON.contains(&inmatning.lonekonto) {
        return Err(AnstalldFel::Validering(
            "Lönekonto måste vara 7010, 7210 eller 7220".into(),
        ));
    }

    let manadslon_ore = inmatning
        .manadslon_kr
        .checked_mul(100)
        .ok_or_else(|| AnstalldFel::Validering("Ogiltig månadslön".into()))?;
    let skatteavdrag_ore = inmatning
        .skatteavdrag_kr
        .checked_mul(100)
        .ok_or_else(|| AnstalldFel::Validering("Ogiltigt skatteavdrag".into()))?;

    Ok(ValideradInmatning {
        namn,
        personnummer,
        manadslon_ore,
        skatteavdrag_ore,
        lonekonto: inmatning.lonekonto,
    })
}

fn las_rad(rad: &rusqlite::Row<'_>) -> rusqlite::Result<Anstalld> {
    let pnr_str: String = rad.get(3)?;
    let personnummer = Personnummer::parsa(&pnr_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let har_bokford: i64 = rad.get(7)?;
    Ok(Anstalld {
        id: rad.get(0)?,
        foretag_id: rad.get(1)?,
        namn: rad.get(2)?,
        personnummer,
        manadslon_ore: rad.get(4)?,
        skatteavdrag_ore: rad.get(5)?,
        lonekonto: rad.get(6)?,
        har_bokford_lon: har_bokford != 0,
        avslutad_vid: rad.get(8)?,
        semesterratt_dagar: rad.get(9)?,
        intjanade_semesterdagar: rad.get(10)?,
        sparade_semesterdagar: rad.get(11)?,
        uttagna_semesterdagar: rad.get(12)?,
        loneform: rad.get(13)?,
        timlon_ore: rad.get(14)?,
        skattetabell_nr: rad.get(15)?,
        skattekolumn: rad.get(16)?,
        jamkning_typ: rad.get(17)?,
        jamkning_varde: rad.get(18)?,
        skapad_vid: rad.get(19)?,
        uppdaterad_vid: rad.get(20)?,
    })
}

const SELECT_ANSTALLD: &str = "SELECT id, foretag_id, namn, personnummer, manadslon_ore,
        skatteavdrag_ore, lonekonto, har_bokford_lon, avslutad_vid,
        semesterratt_dagar, intjanade_semesterdagar, sparade_semesterdagar, uttagna_semesterdagar,
        loneform, timlon_ore, skattetabell_nr, skattekolumn, jamkning_typ, jamkning_varde,
        skapad_vid, uppdaterad_vid
 FROM anstallda";

impl Db {
    /// Listar alla anställda för ett specifikt företag (aktiva först, sedan efter namn).
    pub fn lista_anstallda(&self, foretag_id: i64) -> Result<Vec<Anstalld>, AnstalldFel> {
        self.med_anslutning(|conn| {
            let sql = format!(
                "{SELECT_ANSTALLD}
                 WHERE foretag_id = ?1
                 ORDER BY (avslutad_vid IS NOT NULL) ASC, namn COLLATE NOCASE ASC, id ASC"
            );
            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let rader = stmt
                .query_map(params![foretag_id], las_rad)
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let mut lista = Vec::new();
            for r in rader {
                lista.push(r.map_err(|e| AnstalldFel::Databas(e.to_string()))?);
            }
            Ok(lista)
        })
    }

    /// Hämtar en enskild anställd om den tillhör det angivna företaget.
    pub fn hamta_anstalld(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
    ) -> Result<Option<Anstalld>, AnstalldFel> {
        self.med_anslutning(|conn| {
            let sql = format!("{SELECT_ANSTALLD} WHERE foretag_id = ?1 AND id = ?2");
            conn.query_row(&sql, params![foretag_id, anstalld_id], las_rad)
                .optional()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })
    }

    /// Lägger till en ny anställd för ett företag.
    pub fn skapa_anstalld(
        &self,
        foretag_id: i64,
        inmatning: &AnstalldInmatning,
    ) -> Result<Anstalld, AnstalldFel> {
        let v = validera_inmatning(inmatning)?;
        let ny_id = self.med_anslutning(|conn| {
            let res = conn.execute(
                "INSERT INTO anstallda
                    (foretag_id, namn, personnummer, manadslon_ore, skatteavdrag_ore, lonekonto)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    foretag_id,
                    v.namn,
                    v.personnummer.as_str(),
                    v.manadslon_ore,
                    v.skatteavdrag_ore,
                    v.lonekonto,
                ],
            );
            match res {
                Ok(_) => Ok(conn.last_insert_rowid()),
                Err(rusqlite::Error::SqliteFailure(err, _))
                    if err.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    Err(AnstalldFel::Konflikt(
                        "Det finns redan en anställd med det personnumret i företaget".into(),
                    ))
                }
                Err(e) => Err(AnstalldFel::Databas(e.to_string())),
            }
        })?;

        self.hamta_anstalld(foretag_id, ny_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Ändrar uppgifter för en befintlig anställd i företaget.
    pub fn uppdatera_anstalld(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
        inmatning: &AnstalldInmatning,
    ) -> Result<Anstalld, AnstalldFel> {
        let v = validera_inmatning(inmatning)?;
        let andrade = self.med_anslutning(|conn| {
            let res = conn.execute(
                "UPDATE anstallda
                 SET namn = ?1,
                     personnummer = ?2,
                     manadslon_ore = ?3,
                     skatteavdrag_ore = ?4,
                     lonekonto = ?5,
                     uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?6 AND id = ?7",
                params![
                    v.namn,
                    v.personnummer.as_str(),
                    v.manadslon_ore,
                    v.skatteavdrag_ore,
                    v.lonekonto,
                    foretag_id,
                    anstalld_id,
                ],
            );
            match res {
                Ok(n) => Ok(n),
                Err(rusqlite::Error::SqliteFailure(err, _))
                    if err.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    Err(AnstalldFel::Konflikt(
                        "Det finns redan en annan anställd med det personnumret i företaget".into(),
                    ))
                }
                Err(e) => Err(AnstalldFel::Databas(e.to_string())),
            }
        })?;

        if andrade == 0 {
            return Err(AnstalldFel::HittadesInte);
        }

        self.hamta_anstalld(foretag_id, anstalld_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Markerar en anställd som avslutad. Fungerar även om den anställde har bokförd lön.
    pub fn avsluta_anstalld(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
    ) -> Result<Anstalld, AnstalldFel> {
        let andrade = self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE anstallda
                 SET avslutad_vid = COALESCE(avslutad_vid, datetime('now')),
                     uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?1 AND id = ?2",
                params![foretag_id, anstalld_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        if andrade == 0 {
            return Err(AnstalldFel::HittadesInte);
        }

        self.hamta_anstalld(foretag_id, anstalld_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Tar bort en anställd helt – men nekar om den anställde har bokförd lön.
    pub fn ta_bort_anstalld(&self, foretag_id: i64, anstalld_id: i64) -> Result<(), AnstalldFel> {
        let anstalld = self
            .hamta_anstalld(foretag_id, anstalld_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if anstalld.har_bokford_lon {
            return Err(AnstalldFel::Konflikt(
                "En anställd med bokförd lön kan inte tas bort, men kan avslutas".into(),
            ));
        }

        let raderade = self.med_anslutning(|conn| {
            conn.execute(
                "DELETE FROM anstallda WHERE foretag_id = ?1 AND id = ?2 AND har_bokford_lon = 0",
                params![foretag_id, anstalld_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        if raderade == 0 {
            return Err(AnstalldFel::Konflikt(
                "En anställd med bokförd lön kan inte tas bort, men kan avslutas".into(),
            ));
        }
        Ok(())
    }

    /// Markerar att den anställde har minst en bokförd lön (anropas vid bokföring av lönekörning).
    pub fn markera_bokford_lon(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
    ) -> Result<(), AnstalldFel> {
        let andrade = self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE anstallda
                 SET har_bokford_lon = 1,
                     uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?1 AND id = ?2",
                params![foretag_id, anstalld_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;
        if andrade == 0 {
            return Err(AnstalldFel::HittadesInte);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exempel_inmatning(namn: &str, pnr: &str) -> AnstalldInmatning {
        AnstalldInmatning {
            namn: namn.into(),
            personnummer: pnr.into(),
            manadslon_kr: 40_000,
            skatteavdrag_kr: 11_500,
            lonekonto: 7210,
        }
    }

    #[test]
    fn skapar_andrar_och_avslutar_anstalld() {
        let db = Db::i_minnet().unwrap();
        let a = db
            .skapa_anstalld(1, &exempel_inmatning("Anna Testsson", "19850101-1236"))
            .unwrap();
        assert_eq!(a.manadslon_ore, 4_000_000);
        assert_eq!(a.skatteavdrag_ore, 1_150_000);
        assert_eq!(a.lonekonto, 7210);
        assert!(a.ar_aktiv());

        let uppdaterad = db
            .uppdatera_anstalld(
                1,
                a.id,
                &AnstalldInmatning {
                    namn: "Anna Testsson".into(),
                    personnummer: "19850101-1236".into(),
                    manadslon_kr: 42_000,
                    skatteavdrag_kr: 12_000,
                    lonekonto: 7220,
                },
            )
            .unwrap();
        assert_eq!(uppdaterad.manadslon_kr(), 42_000);
        assert_eq!(uppdaterad.lonekonto, 7220);

        let avslutad = db.avsluta_anstalld(1, a.id).unwrap();
        assert!(!avslutad.ar_aktiv());
    }

    #[test]
    fn samordningsnummer_accepteras_och_felaktigt_pnr_nekas() {
        let db = Db::i_minnet().unwrap();
        let sam = db
            .skapa_anstalld(1, &exempel_inmatning("Sam Ordning", "19900375-1238"))
            .unwrap();
        assert!(sam.personnummer.ar_samordningsnummer());

        let fel = db
            .skapa_anstalld(1, &exempel_inmatning("Fel Person", "19850101-1237"))
            .unwrap_err();
        assert!(matches!(fel, AnstalldFel::Validering(_)));
    }

    #[test]
    fn bokford_lon_hindrar_borttagning_men_tillater_avslut() {
        let db = Db::i_minnet().unwrap();
        let utan_lon = db
            .skapa_anstalld(1, &exempel_inmatning("Ny Anställd", "19850101-1236"))
            .unwrap();
        db.ta_bort_anstalld(1, utan_lon.id).unwrap();
        assert!(db.hamta_anstalld(1, utan_lon.id).unwrap().is_none());

        let med_lon = db
            .skapa_anstalld(1, &exempel_inmatning("Bokförd Anställd", "19900375-1238"))
            .unwrap();
        db.markera_bokford_lon(1, med_lon.id).unwrap();

        let err = db.ta_bort_anstalld(1, med_lon.id).unwrap_err();
        assert!(matches!(err, AnstalldFel::Konflikt(_)));

        let avslutad = db.avsluta_anstalld(1, med_lon.id).unwrap();
        assert!(!avslutad.ar_aktiv());
    }

    #[test]
    fn tva_foretag_isolerade_fran_varandra() {
        let db = Db::i_minnet().unwrap();
        let a1 = db
            .skapa_anstalld(10, &exempel_inmatning("Bolag A Anställd", "19850101-1236"))
            .unwrap();
        let a2 = db
            .skapa_anstalld(20, &exempel_inmatning("Bolag B Anställd", "19850101-1236"))
            .unwrap();

        assert_eq!(db.lista_anstallda(10).unwrap().len(), 1);
        assert_eq!(db.lista_anstallda(10).unwrap()[0].namn, "Bolag A Anställd");
        assert_eq!(db.lista_anstallda(20).unwrap().len(), 1);
        assert_eq!(db.lista_anstallda(20).unwrap()[0].namn, "Bolag B Anställd");

        // Företag 20 kan inte hämta, ändra, avsluta eller ta bort företag 10:s anställd.
        assert!(db.hamta_anstalld(20, a1.id).unwrap().is_none());
        assert!(matches!(
            db.avsluta_anstalld(20, a1.id).unwrap_err(),
            AnstalldFel::HittadesInte
        ));
        assert!(matches!(
            db.ta_bort_anstalld(20, a1.id).unwrap_err(),
            AnstalldFel::HittadesInte
        ));
        assert!(db.hamta_anstalld(10, a2.id).unwrap().is_none());
    }

    #[test]
    fn nekar_ogiltigt_lonekonto_och_skatt_over_lon() {
        let db = Db::i_minnet().unwrap();
        let fel_konto = db
            .skapa_anstalld(
                1,
                &AnstalldInmatning {
                    namn: "Test".into(),
                    personnummer: "19850101-1236".into(),
                    manadslon_kr: 30_000,
                    skatteavdrag_kr: 9_000,
                    lonekonto: 7510,
                },
            )
            .unwrap_err();
        assert!(matches!(fel_konto, AnstalldFel::Validering(_)));

        let for_hog_skatt = db
            .skapa_anstalld(
                1,
                &AnstalldInmatning {
                    namn: "Test".into(),
                    personnummer: "19850101-1236".into(),
                    manadslon_kr: 30_000,
                    skatteavdrag_kr: 35_000,
                    lonekonto: 7210,
                },
            )
            .unwrap_err();
        assert!(matches!(for_hog_skatt, AnstalldFel::Validering(_)));
    }
}
