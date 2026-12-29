//! Skatteverkets allmänna skattetabeller per år och jämkning (Skatteförfarandelagen 11 kap.).
//!
//! Stöder import av Skatteverkets årliga semikolonseparerade skattetabellfil, uppslag på
//! tabellnummer (29–42) och kolumn (1–6) för både krontals- och procentrader, samt jämkning
//! i procent eller fast kronbelopp.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::anstalld::{Anstalld, AnstalldFel};
use crate::db::Db;
use crate::lonekorning::{KorningStatus, LonekorningMedRader};

/// Jämkningsbeslut från Skatteverket för en anställd.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "typ", content = "varde", rename_all = "snake_case")]
pub enum Jamkning {
    Ingen,
    /// Skatteavdrag i hel procent av skattepliktig inkomst (t.ex. 22).
    Procent(i64),
    /// Fast skatteavdrag i hela kronor per månad (t.ex. 0 eller 8 500).
    BeloppKr(i64),
}

impl Jamkning {
    pub fn fran_db(typ: &str, varde: i64) -> Self {
        match typ {
            "procent" => Self::Procent(varde),
            "belopp" => Self::BeloppKr(varde),
            _ => Self::Ingen,
        }
    }
}

/// Indata för att konfigurera skattetabell och/eller jämkning på en anställd.
#[derive(Debug, Clone, Deserialize)]
pub struct KonfigureraSkattInmatning {
    /// Tabellnummer (29–42), eller `None` för manuellt skatteavdrag.
    pub skattetabell_nr: Option<i32>,
    /// Kolumn 1–6 (standard 1).
    #[serde(default = "standard_kolumn")]
    pub skattekolumn: i32,
    /// Jämkningstyp: `"ingen"`, `"procent"` eller `"belopp"`.
    #[serde(default = "standard_jamkning_typ")]
    pub jamkning_typ: String,
    /// Procentsats (0–100) eller belopp i hela kronor beroende på `jamkning_typ`.
    #[serde(default)]
    pub jamkning_varde: i64,
}

fn standard_kolumn() -> i32 {
    1
}

fn standard_jamkning_typ() -> String {
    "ingen".to_string()
}

/// Indata för import av Skatteverkets årliga skattetabellfil.
#[derive(Debug, Clone, Deserialize)]
pub struct ImporteraTabellInmatning {
    pub ar: i32,
    pub csv: String,
}

struct ParsadTabellRad {
    tabellnr: i32,
    inkomst_fran_kr: i64,
    inkomst_tom_kr: i64,
    ar_procent: bool,
    kolumner: [i64; 6],
}

/// Tolkar rader i Skatteverkets semikolonseparerade tabellformat (både 10-kolumners och 11-kolumners med `30B`).
fn parsa_skatteverket_csv(ar: i32, csv_text: &str) -> Result<Vec<ParsadTabellRad>, AnstalldFel> {
    if !(2020..=2100).contains(&ar) {
        return Err(AnstalldFel::Validering("Ogiltigt år för skattetabell".into()));
    }
    let mut rader = Vec::new();
    for (radnr, ra) in csv_text.lines().enumerate() {
        let linje = ra.trim();
        if linje.is_empty() || linje.starts_with('#') {
            continue;
        }
        let delar: Vec<&str> = linje.split(';').map(str::trim).collect();
        // Hoppa över rubrikrad
        if delar
            .first()
            .is_some_and(|s| s.chars().any(|c| c.is_alphabetic()) && *s != "30B")
        {
            continue;
        }

        // Format A: `År;Tabellnr;Från;Tom;K1;K2;K3;K4;K5;K6` (10 fält)
        // Format B: `30B;Tabellnr;Från;Tom;K1;K2;K3;K4;K5;K6` (10 fält, Skatteverkets månadstabell)
        // Format C: `År;30B;Tabellnr;Från;Tom;K1;K2;K3;K4;K5;K6` (11 fält)
        let offset = if delar.len() >= 11 && delar[1] == "30B" {
            2
        } else if delar.len() >= 10 {
            1
        } else {
            return Err(AnstalldFel::Validering(format!(
                "Ogiltigt antal kolumner på rad {} i skattetabellen",
                radnr + 1
            )));
        };

        // Om raden börjar med inkomsttyp annan än 30B (t.ex. 14B för 2-veckorslön), hoppa över den.
        if delar[0].ends_with('B') && delar[0] != "30B" {
            continue;
        }
        if delar.len() >= 11 && delar[1].ends_with('B') && delar[1] != "30B" {
            continue;
        }

        let tabellnr: i32 = delar[offset].parse().map_err(|_| {
            AnstalldFel::Validering(format!("Ogiltigt tabellnummer på rad {}", radnr + 1))
        })?;
        let inkomst_fran_kr: i64 = delar[offset + 1].replace(' ', "").parse().map_err(|_| {
            AnstalldFel::Validering(format!("Ogiltig startinkomst på rad {}", radnr + 1))
        })?;
        let tom_str = delar[offset + 2].replace(' ', "");
        let (inkomst_tom_kr, oppet_tak) = if tom_str.is_empty() || tom_str == "-" {
            (i64::MAX, true)
        } else {
            let v: i64 = tom_str.parse().map_err(|_| {
                AnstalldFel::Validering(format!("Ogiltig slutinkomst på rad {}", radnr + 1))
            })?;
            (v, false)
        };

        let mut ar_procent = oppet_tak;
        let mut kolumner = [0_i64; 6];
        for (i, kol) in kolumner.iter_mut().enumerate() {
            let ra_k = delar.get(offset + 3 + i).copied().unwrap_or("0");
            if ra_k.ends_with('%') {
                ar_procent = true;
            }
            let ren = ra_k.trim_end_matches('%').replace(' ', "");
            *kol = if ren.is_empty() {
                0
            } else {
                ren.parse::<i64>().map_err(|_| {
                    AnstalldFel::Validering(format!(
                        "Ogiltigt kolumnvärde på rad {}",
                        radnr + 1
                    ))
                })?
            };
        }

        // Skatteverkets procentrader har alltid låga tal (<= 100) trots hög inkomst (t.ex. > 80 000 kr).
        if inkomst_fran_kr >= 80_000 && kolumner[0] > 0 && kolumner[0] <= 100 {
            ar_procent = true;
        }

        rader.push(ParsadTabellRad {
            tabellnr,
            inkomst_fran_kr,
            inkomst_tom_kr,
            ar_procent,
            kolumner,
        });
    }

    if rader.is_empty() {
        return Err(AnstalldFel::Validering(
            "Skattetabellfilen innehöll inga giltiga rader för månadslön (30B)".into(),
        ));
    }
    Ok(rader)
}

impl Db {
    /// Importerar (eller uppdaterar) Skatteverkets skattetabell för angivet år.
    pub fn importera_skattetabell(&self, ar: i32, csv_text: &str) -> Result<usize, AnstalldFel> {
        let rader = parsa_skatteverket_csv(ar, csv_text)?;
        let antal = rader.len();

        self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            for r in &rader {
                tx.execute(
                    "INSERT OR REPLACE INTO skattetabell_rader
                        (ar, tabellnr, inkomst_fran_kr, inkomst_tom_kr, ar_procent,
                         kolumn_1, kolumn_2, kolumn_3, kolumn_4, kolumn_5, kolumn_6)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        ar,
                        r.tabellnr,
                        r.inkomst_fran_kr,
                        r.inkomst_tom_kr,
                        i64::from(r.ar_procent),
                        r.kolumner[0],
                        r.kolumner[1],
                        r.kolumner[2],
                        r.kolumner[3],
                        r.kolumner[4],
                        r.kolumner[5],
                    ],
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            }
            tx.commit()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            Ok(())
        })?;
        Ok(antal)
    }

    /// Listar vilka kalenderår som har importerade skattetabeller.
    pub fn importerade_skattetabell_ar(&self) -> Result<Vec<i32>, AnstalldFel> {
        self.med_anslutning(|conn| {
            let mut stmt = conn
                .prepare("SELECT DISTINCT ar FROM skattetabell_rader ORDER BY ar DESC")
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let rader = stmt
                .query_map([], |r| r.get::<_, i32>(0))
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let mut ut = Vec::new();
            for r in rader {
                ut.push(r.map_err(|e| AnstalldFel::Databas(e.to_string()))?);
            }
            Ok(ut)
        })
    }

    /// Konfigurerar skattetabell, kolumn och eventuell jämkning för en anställd.
    pub fn konfigurera_skatt(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
        inmatning: &KonfigureraSkattInmatning,
    ) -> Result<Anstalld, AnstalldFel> {
        if let Some(nr) = inmatning.skattetabell_nr {
            if !(29..=42).contains(&nr) {
                return Err(AnstalldFel::Validering(
                    "Skattetabellnummer måste vara mellan 29 och 42".into(),
                ));
            }
        }
        if !(1..=6).contains(&inmatning.skattekolumn) {
            return Err(AnstalldFel::Validering(
                "Skattekolumn måste vara mellan 1 och 6".into(),
            ));
        }
        match inmatning.jamkning_typ.as_str() {
            "ingen" => {}
            "procent" if (0..=100).contains(&inmatning.jamkning_varde) => {}
            "belopp" if inmatning.jamkning_varde >= 0 => {}
            _ => {
                return Err(AnstalldFel::Validering(
                    "Ogiltig jämkning (ange ingen, procent 0–100 eller belopp >= 0)".into(),
                ));
            }
        }

        let n = self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE anstallda
                 SET skattetabell_nr = ?1,
                     skattekolumn = ?2,
                     jamkning_typ = ?3,
                     jamkning_varde = ?4,
                     uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?5 AND id = ?6",
                params![
                    inmatning.skattetabell_nr,
                    inmatning.skattekolumn,
                    inmatning.jamkning_typ,
                    inmatning.jamkning_varde,
                    foretag_id,
                    anstalld_id,
                ],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;
        if n == 0 {
            return Err(AnstalldFel::HittadesInte);
        }
        self.hamta_anstalld(foretag_id, anstalld_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Slår upp skatteavdrag i ören utifrån jämkning eller importerad skattetabell för angivet år.
    pub fn sla_upp_skatt(
        &self,
        ar: i32,
        tabellnr: Option<i32>,
        kolumn: i32,
        skattepliktig_ore: i64,
        jamkning: Jamkning,
    ) -> Result<Option<i64>, AnstalldFel> {
        if skattepliktig_ore <= 0 {
            return Ok(Some(0));
        }
        let inkomst_kr = skattepliktig_ore / 100;

        match jamkning {
            Jamkning::BeloppKr(kr) => {
                let skatt_ore = (kr.max(0) * 100).min(skattepliktig_ore);
                return Ok(Some(skatt_ore));
            }
            Jamkning::Procent(pct) => {
                let skatt_kr = (inkomst_kr * pct.clamp(0, 100)) / 100;
                return Ok(Some(skatt_kr * 100));
            }
            Jamkning::Ingen => {}
        }

        let Some(nr) = tabellnr else {
            return Ok(None);
        };
        if !(1..=6).contains(&kolumn) {
            return Err(AnstalldFel::Validering(
                "Skattekolumn måste vara mellan 1 och 6".into(),
            ));
        }

        let (ar_finns, hittad) = self.med_anslutning(|conn| {
            let antal: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM skattetabell_rader WHERE ar = ?1 AND tabellnr = ?2",
                    params![ar, nr],
                    |r| r.get(0),
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            if antal == 0 {
                return Ok((false, None));
            }
            let kol_sql = match kolumn {
                1 => "kolumn_1",
                2 => "kolumn_2",
                3 => "kolumn_3",
                4 => "kolumn_4",
                5 => "kolumn_5",
                _ => "kolumn_6",
            };
            let sql = format!(
                "SELECT ar_procent, {kol_sql}
                 FROM skattetabell_rader
                 WHERE ar = ?1 AND tabellnr = ?2
                   AND inkomst_fran_kr <= ?3 AND inkomst_tom_kr >= ?3
                 LIMIT 1"
            );
            let rad = conn
                .query_row(&sql, params![ar, nr, inkomst_kr], |r| {
                    Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)?))
                })
                .optional()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            Ok((true, rad))
        })?;

        if !ar_finns {
            return Err(AnstalldFel::Validering(format!(
                "Skattetabell {nr} för år {ar} saknas. Importera årets tabell från Skatteverket."
            )));
        }
        let Some((ar_procent, varde)) = hittad else {
            return Err(AnstalldFel::Validering(format!(
                "Inkomst {inkomst_kr} kr hittades inte i skattetabell {nr} för år {ar}"
            )));
        };

        let skatt_kr = if ar_procent {
            (inkomst_kr * varde) / 100
        } else {
            varde
        };
        Ok(Some((skatt_kr * 100).min(skattepliktig_ore)))
    }

    /// Beräknar och uppdaterar skatteavdraget på en rad i ett lönekörningsutkast utifrån
    /// den anställdes skattetabell/jämkning och radens bruttolön + skattepliktiga förmåner.
    pub fn berakna_skatt_pa_rad(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Utkast {
            return Err(AnstalldFel::Konflikt(
                "Skatteavdrag kan bara räknas om så länge körningen är ett utkast".into(),
            ));
        }
        let rad = korning
            .rader
            .iter()
            .find(|r| r.id == rad_id)
            .ok_or(AnstalldFel::HittadesInte)?;
        let anstalld = self
            .hamta_anstalld(foretag_id, rad.anstalld_id)?
            .ok_or(AnstalldFel::HittadesInte)?;

        let underlag_ore = rad.brutto_ore + rad.skattepliktig_forman_ore;
        let jamkning = Jamkning::fran_db(&anstalld.jamkning_typ, anstalld.jamkning_varde);
        let Some(ny_skatt_ore) = self.sla_upp_skatt(
            korning.korning.ar,
            anstalld.skattetabell_nr,
            anstalld.skattekolumn,
            underlag_ore,
            jamkning,
        )?
        else {
            return Err(AnstalldFel::Validering(
                "Den anställde har varken skattetabell eller jämkning angiven".into(),
            ));
        };
        let skatt_begransad = ny_skatt_ore.min(rad.brutto_ore);
        let ny_netto_ore = rad.brutto_ore - skatt_begransad;

        self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE lonekorning_rader
                 SET skatt_ore = ?1, netto_ore = ?2
                 WHERE id = ?3 AND korning_id = ?4",
                params![skatt_begransad, ny_netto_ore, rad_id, korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;
    use crate::lonekorning::NyLonekorning;

    const EXEMPEL_CSV: &str = "\
År;Tabellnr;Inkomst fr.o.m.;Inkomst t.o.m.;Kolumn 1;Kolumn 2;Kolumn 3;Kolumn 4;Kolumn 5;Kolumn 6
2026;32;39801;40000;9123;7800;8500;9000;9200;9500
2026;32;80001;;52%;50%;51%;52%;52%;53%
";

    #[test]
    fn importerar_tabell_och_slar_upp_belopp_procent_och_jamkning() {
        let db = Db::i_minnet().unwrap();
        let antal = db.importera_skattetabell(2026, EXEMPEL_CSV).unwrap();
        assert_eq!(antal, 2);
        assert_eq!(db.importerade_skattetabell_ar().unwrap(), vec![2026]);

        // Vanlig tabellrad: 40 000 kr, tabell 32 kolumn 1 -> 9 123 kr
        let s1 = db
            .sla_upp_skatt(2026, Some(32), 1, 4_000_000, Jamkning::Ingen)
            .unwrap();
        assert_eq!(s1, Some(912_300));

        // Kolumn 2 (pensionär): 7 800 kr
        let s2 = db
            .sla_upp_skatt(2026, Some(32), 2, 4_000_000, Jamkning::Ingen)
            .unwrap();
        assert_eq!(s2, Some(780_000));

        // Hög inkomst (procentrad): 100 000 kr * 52 % = 52 000 kr
        let shog = db
            .sla_upp_skatt(2026, Some(32), 1, 10_000_000, Jamkning::Ingen)
            .unwrap();
        assert_eq!(shog, Some(5_200_000));

        // Jämkning i procent (20 % av 40 000 kr = 8 000 kr) går före tabell
        let jp = db
            .sla_upp_skatt(2026, Some(32), 1, 4_000_000, Jamkning::Procent(20))
            .unwrap();
        assert_eq!(jp, Some(800_000));

        // Jämkning fast belopp (0 kr)
        let jb = db
            .sla_upp_skatt(2026, Some(32), 1, 4_000_000, Jamkning::BeloppKr(0))
            .unwrap();
        assert_eq!(jb, Some(0));

        // Saknad tabell för annat år (2027) -> tydligt fel
        assert!(db
            .sla_upp_skatt(2027, Some(32), 1, 4_000_000, Jamkning::Ingen)
            .is_err());
    }

    #[test]
    fn lonekorning_anvander_skattetabell_automatiskt() {
        let db = Db::i_minnet().unwrap();
        db.importera_skattetabell(2026, EXEMPEL_CSV).unwrap();

        let a = db
            .skapa_anstalld(
                1,
                &AnstalldInmatning {
                    namn: "Tabell Test".into(),
                    personnummer: "19850101-1236".into(),
                    manadslon_kr: 40_000,
                    skatteavdrag_kr: 0,
                    lonekonto: 7210,
                },
            )
            .unwrap();
        db.konfigurera_skatt(
            1,
            a.id,
            &KonfigureraSkattInmatning {
                skattetabell_nr: Some(32),
                skattekolumn: 1,
                jamkning_typ: "ingen".into(),
                jamkning_varde: 0,
            },
        )
        .unwrap();

        let k = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 5,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        assert_eq!(k.rader[0].skatt_ore, 912_300);
        assert_eq!(k.rader[0].netto_ore, 3_087_700);
    }
}
