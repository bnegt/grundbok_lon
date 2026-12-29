//! Månatliga lönekörningar i tre steg: utkast, granskad och bokförd.

use std::fmt;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::anstalld::AnstalldFel;
use crate::avgift::{berakna_arbetsgivaravgift, satser_for_ar};
use crate::db::Db;
use crate::personnummer::Personnummer;

/// Status för en månatlig lönekörning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KorningStatus {
    Utkast,
    Granskad,
    Bokford,
}

impl KorningStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Utkast => "utkast",
            Self::Granskad => "granskad",
            Self::Bokford => "bokford",
        }
    }

    pub fn parsa(s: &str) -> Result<Self, AnstalldFel> {
        match s {
            "utkast" => Ok(Self::Utkast),
            "granskad" => Ok(Self::Granskad),
            "bokford" => Ok(Self::Bokford),
            _ => Err(AnstalldFel::Databas(format!("Okänd körningsstatus: {s}"))),
        }
    }

    pub fn etikett(&self) -> &'static str {
        match self {
            Self::Utkast => "Utkast",
            Self::Granskad => "Granskad",
            Self::Bokford => "Bokförd",
        }
    }
}

/// Huvudpost för en månatlig lönekörning.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Lonekorning {
    pub id: i64,
    pub foretag_id: i64,
    pub ar: i32,
    pub manad: u32,
    pub utbetalningsdag: String,
    pub status: KorningStatus,
    pub rattad: bool,
    pub verifikation_id: Option<i64>,
    pub verifikation_nummer: Option<String>,
    pub skatt_verifikation_id: Option<i64>,
    pub skapad_vid: String,
    pub uppdaterad_vid: String,
    pub bokford_vid: Option<String>,
}

/// En rad (en anställd) i en lönekörning. Alla belopp är heltal i ören.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LonekorningRad {
    pub id: i64,
    pub korning_id: i64,
    pub anstalld_id: i64,
    pub anstalld_namn: String,
    pub personnummer: Personnummer,
    pub fodelsear: i32,
    pub lonekonto: i32,
    pub loneform: String,
    pub timlon_ore: i64,
    pub arbetade_timmar_hundradelar: i64,
    pub grund_brutto_ore: i64,
    pub semesterdagar: i32,
    pub semestertillagg_ore: i64,
    pub semesterersattning_dagar: i32,
    pub semesterersattning_ore: i64,
    pub sjukavdrag_ore: i64,
    pub sjuklon_ore: i64,
    pub karensavdrag_ore: i64,
    pub skattepliktig_forman_ore: i64,
    pub bilforman_ore: i64,
    pub ovrig_forman_ore: i64,
    pub har_kostforman: bool,
    pub brutto_ore: i64,
    pub skatt_ore: i64,
    pub arbetsgivaravgift_ore: i64,
    pub netto_ore: i64,
    pub avgift_text: String,
}

impl fmt::Debug for LonekorningRad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LonekorningRad")
            .field("id", &self.id)
            .field("korning_id", &self.korning_id)
            .field("anstalld_id", &self.anstalld_id)
            .field("anstalld_namn", &self.anstalld_namn)
            .field("personnummer", &self.personnummer)
            .field("fodelsear", &self.fodelsear)
            .field("lonekonto", &self.lonekonto)
            .field("brutto_ore", &self.brutto_ore)
            .field("skatt_ore", &self.skatt_ore)
            .field("arbetsgivaravgift_ore", &self.arbetsgivaravgift_ore)
            .field("netto_ore", &self.netto_ore)
            .finish()
    }
}

/// Lönekörning tillsammans med alla rader och summeringar i ören.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LonekorningMedRader {
    #[serde(flatten)]
    pub korning: Lonekorning,
    pub rader: Vec<LonekorningRad>,
    pub summa_brutto_ore: i64,
    pub summa_skatt_ore: i64,
    pub summa_arbetsgivaravgift_ore: i64,
    pub summa_netto_ore: i64,
}

/// Indata för att skapa en ny månatlig lönekörning.
#[derive(Debug, Clone, Deserialize)]
pub struct NyLonekorning {
    pub ar: i32,
    pub manad: u32,
    #[serde(default)]
    pub utbetalningsdag: Option<String>,
}

/// Indata för att ändra bruttolön och skatteavdrag på en rad i ett utkast.
#[derive(Debug, Clone, Deserialize)]
pub struct UppdateraRadInmatning {
    pub brutto_kr: i64,
    pub skatt_kr: i64,
}

fn validera_datum_str(s: &str) -> Result<String, AnstalldFel> {
    let ren = s.trim();
    let delar: Vec<&str> = ren.split('-').collect();
    if delar.len() != 3 || delar[0].len() != 4 || delar[1].len() != 2 || delar[2].len() != 2 {
        return Err(AnstalldFel::Validering(
            "Utbetalningsdag måste anges som ÅÅÅÅ-MM-DD".into(),
        ));
    }
    let ar: i32 = delar[0]
        .parse()
        .map_err(|_| AnstalldFel::Validering("Ogiltigt år i utbetalningsdag".into()))?;
    let manad: u32 = delar[1]
        .parse()
        .map_err(|_| AnstalldFel::Validering("Ogiltig månad i utbetalningsdag".into()))?;
    let dag: u32 = delar[2]
        .parse()
        .map_err(|_| AnstalldFel::Validering("Ogiltig dag i utbetalningsdag".into()))?;
    if !(2000..=2100).contains(&ar) || !(1..=12).contains(&manad) || !(1..=31).contains(&dag) {
        return Err(AnstalldFel::Validering("Ogiltig utbetalningsdag".into()));
    }
    Ok(format!("{ar:04}-{manad:02}-{dag:02}"))
}

fn las_korning(rad: &rusqlite::Row<'_>) -> rusqlite::Result<Lonekorning> {
    let status_str: String = rad.get(5)?;
    let status = KorningStatus::parsa(&status_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let rattad_int: i64 = rad.get(6)?;
    let manad_i64: i64 = rad.get(3)?;
    Ok(Lonekorning {
        id: rad.get(0)?,
        foretag_id: rad.get(1)?,
        ar: rad.get(2)?,
        manad: manad_i64 as u32,
        utbetalningsdag: rad.get(4)?,
        status,
        rattad: rattad_int != 0,
        verifikation_id: rad.get(7)?,
        verifikation_nummer: rad.get(8)?,
        skatt_verifikation_id: rad.get(9)?,
        skapad_vid: rad.get(10)?,
        uppdaterad_vid: rad.get(11)?,
        bokford_vid: rad.get(12)?,
    })
}

fn las_rad(rad: &rusqlite::Row<'_>) -> rusqlite::Result<LonekorningRad> {
    let pnr_str: String = rad.get(4)?;
    let personnummer = Personnummer::parsa(&pnr_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(LonekorningRad {
        id: rad.get(0)?,
        korning_id: rad.get(1)?,
        anstalld_id: rad.get(2)?,
        anstalld_namn: rad.get(3)?,
        personnummer,
        fodelsear: rad.get(5)?,
        lonekonto: rad.get(6)?,
        loneform: rad.get(7)?,
        timlon_ore: rad.get(8)?,
        arbetade_timmar_hundradelar: rad.get(9)?,
        grund_brutto_ore: rad.get(10)?,
        semesterdagar: rad.get(11)?,
        semestertillagg_ore: rad.get(12)?,
        semesterersattning_dagar: rad.get(13)?,
        semesterersattning_ore: rad.get(14)?,
        sjukavdrag_ore: rad.get(15)?,
        sjuklon_ore: rad.get(16)?,
        karensavdrag_ore: rad.get(17)?,
        skattepliktig_forman_ore: rad.get(18)?,
        bilforman_ore: rad.get(19)?,
        ovrig_forman_ore: rad.get(20)?,
        har_kostforman: rad.get::<_, i64>(21)? != 0,
        brutto_ore: rad.get(22)?,
        skatt_ore: rad.get(23)?,
        arbetsgivaravgift_ore: rad.get(24)?,
        netto_ore: rad.get(25)?,
        avgift_text: rad.get(26)?,
    })
}

const SELECT_KORNING: &str = "SELECT id, foretag_id, ar, manad, utbetalningsdag, status, rattad,
        verifikation_id, verifikation_nummer, skatt_verifikation_id,
        skapad_vid, uppdaterad_vid, bokford_vid
 FROM lonekorningar";

const SELECT_RAD: &str = "SELECT id, korning_id, anstalld_id, anstalld_namn, personnummer,
        fodelsear, lonekonto, loneform, timlon_ore, arbetade_timmar_hundradelar,
        grund_brutto_ore, semesterdagar, semestertillagg_ore,
        semesterersattning_dagar, semesterersattning_ore,
        sjukavdrag_ore, sjuklon_ore, karensavdrag_ore,
        skattepliktig_forman_ore, bilforman_ore, ovrig_forman_ore, har_kostforman,
        brutto_ore, skatt_ore, arbetsgivaravgift_ore, netto_ore, avgift_text
 FROM lonekorning_rader";

impl Db {
    /// Skapar en ny månatlig lönekörning (utkast) med alla aktiva anställda i företaget.
    pub fn skapa_lonekorning(
        &self,
        foretag_id: i64,
        inmatning: &NyLonekorning,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        if !(1..=12).contains(&inmatning.manad) {
            return Err(AnstalldFel::Validering("Ogiltig månad (1–12)".into()));
        }
        // Stoppa körningen om arbetsgivaravgiftssatser saknas för året.
        satser_for_ar(inmatning.ar).map_err(AnstalldFel::Validering)?;

        let utbetalningsdag = match &inmatning.utbetalningsdag {
            Some(d) if !d.trim().is_empty() => validera_datum_str(d)?,
            _ => format!("{:04}-{:02}-25", inmatning.ar, inmatning.manad),
        };

        let aktiva: Vec<_> = self
            .lista_anstallda(foretag_id)?
            .into_iter()
            .filter(|a| a.ar_aktiv())
            .collect();
        if aktiva.is_empty() {
            return Err(AnstalldFel::Validering(
                "Det finns inga aktiva anställda att skapa lönekörning för".into(),
            ));
        }

        // Beräkna alla rader innan transaktionen påbörjas.
        let mut beraknade = Vec::with_capacity(aktiva.len());
        for a in aktiva {
            let fodelsear = a.personnummer.fodelsear();
            let (start_brutto, start_skatt) = if a.loneform == "timme" {
                (0, 0)
            } else {
                let jamkning =
                    crate::skattetabell::Jamkning::fran_db(&a.jamkning_typ, a.jamkning_varde);
                let skatt = self
                    .sla_upp_skatt(
                        inmatning.ar,
                        a.skattetabell_nr,
                        a.skattekolumn,
                        a.manadslon_ore,
                        jamkning,
                    )?
                    .unwrap_or(a.skatteavdrag_ore);
                (a.manadslon_ore, skatt)
            };
            let avgift =
                berakna_arbetsgivaravgift(inmatning.ar, inmatning.manad, fodelsear, start_brutto)
                    .map_err(AnstalldFel::Validering)?;
            let netto_ore = start_brutto - start_skatt;
            beraknade.push((a, fodelsear, start_brutto, start_skatt, avgift, netto_ore));
        }

        let korning_id = self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;

            let res = tx.execute(
                "INSERT INTO lonekorningar (foretag_id, ar, manad, utbetalningsdag, status)
                 VALUES (?1, ?2, ?3, ?4, 'utkast')",
                params![foretag_id, inmatning.ar, inmatning.manad as i64, utbetalningsdag],
            );
            match res {
                Ok(_) => {}
                Err(rusqlite::Error::SqliteFailure(err, _))
                    if err.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    return Err(AnstalldFel::Konflikt(format!(
                        "Det finns redan en lönekörning för {:04}-{:02}",
                        inmatning.ar, inmatning.manad
                    )));
                }
                Err(e) => return Err(AnstalldFel::Databas(e.to_string())),
            }
            let kid = tx.last_insert_rowid();

            for (a, fodelsear, start_brutto, start_skatt, avgift, netto_ore) in &beraknade {
                tx.execute(
                    "INSERT INTO lonekorning_rader
                        (korning_id, anstalld_id, anstalld_namn, personnummer, fodelsear,
                         lonekonto, loneform, timlon_ore, grund_brutto_ore, brutto_ore,
                         skatt_ore, arbetsgivaravgift_ore, netto_ore, avgift_text)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        kid,
                        a.id,
                        a.namn,
                        a.personnummer.as_str(),
                        fodelsear,
                        a.lonekonto,
                        a.loneform,
                        a.timlon_ore,
                        start_brutto,
                        start_skatt,
                        avgift.avgift_ore,
                        netto_ore,
                        avgift.text,
                    ],
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            }

            tx.commit()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            Ok(kid)
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Listar alla lönekörningar för ett företag, nyast först.
    pub fn lista_lonekorningar(
        &self,
        foretag_id: i64,
    ) -> Result<Vec<LonekorningMedRader>, AnstalldFel> {
        let korningar: Vec<Lonekorning> = self.med_anslutning(|conn| {
            let sql = format!(
                "{SELECT_KORNING} WHERE foretag_id = ?1 ORDER BY ar DESC, manad DESC, id DESC"
            );
            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let rader = stmt
                .query_map(params![foretag_id], las_korning)
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let mut ut = Vec::new();
            for r in rader {
                ut.push(r.map_err(|e| AnstalldFel::Databas(e.to_string()))?);
            }
            Ok(ut)
        })?;

        let mut resultat = Vec::with_capacity(korningar.len());
        for k in korningar {
            let rader = self.hamta_rader(k.id)?;
            resultat.push(sammanstall_korning(k, rader));
        }
        Ok(resultat)
    }

    /// Hämtar en enskild lönekörning med alla rader om den tillhör företaget.
    pub fn hamta_lonekorning(
        &self,
        foretag_id: i64,
        korning_id: i64,
    ) -> Result<Option<LonekorningMedRader>, AnstalldFel> {
        let korning = self.med_anslutning(|conn| {
            let sql = format!("{SELECT_KORNING} WHERE foretag_id = ?1 AND id = ?2");
            conn.query_row(&sql, params![foretag_id, korning_id], las_korning)
                .optional()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        let Some(k) = korning else {
            return Ok(None);
        };
        let rader = self.hamta_rader(k.id)?;
        Ok(Some(sammanstall_korning(k, rader)))
    }

    fn hamta_rader(&self, korning_id: i64) -> Result<Vec<LonekorningRad>, AnstalldFel> {
        self.med_anslutning(|conn| {
            let sql = format!("{SELECT_RAD} WHERE korning_id = ?1 ORDER BY id ASC");
            let mut stmt = conn
                .prepare(&sql)
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let rader = stmt
                .query_map(params![korning_id], las_rad)
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let mut ut = Vec::new();
            for r in rader {
                ut.push(r.map_err(|e| AnstalldFel::Databas(e.to_string()))?);
            }
            Ok(ut)
        })
    }

    /// Ändrar bruttolön och skatteavdrag för en enskild anställd i ett utkast.
    pub fn uppdatera_lonekorning_rad(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
        inmatning: &UppdateraRadInmatning,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        if inmatning.brutto_kr < 0 {
            return Err(AnstalldFel::Validering(
                "Bruttolön kan inte vara negativ".into(),
            ));
        }
        if inmatning.skatt_kr < 0 {
            return Err(AnstalldFel::Validering(
                "Skatteavdrag kan inte vara negativt".into(),
            ));
        }
        if inmatning.skatt_kr > inmatning.brutto_kr {
            return Err(AnstalldFel::Validering(
                "Skatteavdraget kan inte vara större än bruttolönen".into(),
            ));
        }

        let brutto_ore = inmatning
            .brutto_kr
            .checked_mul(100)
            .ok_or_else(|| AnstalldFel::Validering("Ogiltig bruttolön".into()))?;
        let skatt_ore = inmatning
            .skatt_kr
            .checked_mul(100)
            .ok_or_else(|| AnstalldFel::Validering("Ogiltigt skatteavdrag".into()))?;

        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Utkast {
            return Err(AnstalldFel::Konflikt(
                "Bara en lönekörning i läget utkast kan ändras".into(),
            ));
        }
        let rad = korning
            .rader
            .iter()
            .find(|r| r.id == rad_id)
            .ok_or(AnstalldFel::HittadesInte)?;

        let total_brutto_ore = brutto_ore + rad.semestertillagg_ore + rad.semesterersattning_ore;
        let avgift = berakna_arbetsgivaravgift(
            korning.korning.ar,
            korning.korning.manad,
            rad.fodelsear,
            total_brutto_ore,
        )
        .map_err(AnstalldFel::Validering)?;
        let netto_ore = total_brutto_ore - skatt_ore;

        self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let n = tx
                .execute(
                    "UPDATE lonekorning_rader
                     SET grund_brutto_ore = ?1, brutto_ore = ?2, skatt_ore = ?3,
                         arbetsgivaravgift_ore = ?4, netto_ore = ?5, avgift_text = ?6
                     WHERE id = ?7 AND korning_id = ?8",
                    params![
                        brutto_ore,
                        total_brutto_ore,
                        skatt_ore,
                        avgift.avgift_ore,
                        netto_ore,
                        avgift.text,
                        rad_id,
                        korning_id,
                    ],
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            if n == 0 {
                return Err(AnstalldFel::HittadesInte);
            }
            tx.execute(
                "UPDATE lonekorningar SET uppdaterad_vid = datetime('now') WHERE id = ?1",
                params![korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            tx.commit()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            Ok(())
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Flyttar en körning från `utkast` till `granskad`.
    pub fn markera_granskad(
        &self,
        foretag_id: i64,
        korning_id: i64,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        match korning.korning.status {
            KorningStatus::Bokford => {
                return Err(AnstalldFel::Konflikt("En bokförd körning är låst".into()));
            }
            KorningStatus::Granskad => return Ok(korning),
            KorningStatus::Utkast => {}
        }

        self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE lonekorningar
                 SET status = 'granskad', uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?1 AND id = ?2 AND status = 'utkast'",
                params![foretag_id, korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Flyttar en körning tillbaka från `granskad` till `utkast`. En bokförd körning är låst.
    pub fn aterga_till_utkast(
        &self,
        foretag_id: i64,
        korning_id: i64,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        match korning.korning.status {
            KorningStatus::Bokford => {
                return Err(AnstalldFel::Konflikt("En bokförd körning är låst".into()));
            }
            KorningStatus::Utkast => return Ok(korning),
            KorningStatus::Granskad => {}
        }

        self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE lonekorningar
                 SET status = 'utkast', uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?1 AND id = ?2 AND status = 'granskad'",
                params![foretag_id, korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Låser och markerar en granskad körning som bokförd samt sätter `har_bokford_lon = 1`
    /// på alla ingående anställda.
    pub fn markera_bokford(
        &self,
        foretag_id: i64,
        korning_id: i64,
        verifikation_id: Option<i64>,
        verifikation_nummer: Option<&str>,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        match korning.korning.status {
            KorningStatus::Bokford => {
                return Err(AnstalldFel::Konflikt("Körningen är redan bokförd".into()));
            }
            KorningStatus::Utkast => {
                return Err(AnstalldFel::Konflikt(
                    "Körningen måste granskas innan den kan bokföras".into(),
                ));
            }
            KorningStatus::Granskad => {}
        }

        self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let n = tx
                .execute(
                    "UPDATE lonekorningar
                     SET status = 'bokford',
                         verifikation_id = ?1,
                         verifikation_nummer = ?2,
                         bokford_vid = datetime('now'),
                         uppdaterad_vid = datetime('now')
                     WHERE foretag_id = ?3 AND id = ?4 AND status = 'granskad'",
                    params![verifikation_id, verifikation_nummer, foretag_id, korning_id],
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            if n == 0 {
                return Err(AnstalldFel::Konflikt("Körningen kunde inte bokföras".into()));
            }
            tx.execute(
                "UPDATE anstallda
                 SET har_bokford_lon = 1,
                     uttagna_semesterdagar = uttagna_semesterdagar + COALESCE(
                         (SELECT r.semesterdagar + r.semesterersattning_dagar
                          FROM lonekorning_rader r
                          WHERE r.korning_id = ?2 AND r.anstalld_id = anstallda.id),
                         0
                     ),
                     uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?1
                   AND id IN (SELECT anstalld_id FROM lonekorning_rader WHERE korning_id = ?2)",
                params![foretag_id, korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            tx.commit()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            Ok(())
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Tar bort en lönekörning som inte är bokförd. En bokförd körning är låst.
    pub fn ta_bort_lonekorning(
        &self,
        foretag_id: i64,
        korning_id: i64,
    ) -> Result<(), AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status == KorningStatus::Bokford {
            return Err(AnstalldFel::Konflikt(
                "En bokförd körning är låst och kan inte tas bort".into(),
            ));
        }

        self.med_anslutning(|conn| {
            conn.execute(
                "DELETE FROM lonekorningar WHERE foretag_id = ?1 AND id = ?2 AND status != 'bokford'",
                params![foretag_id, korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;
        Ok(())
    }

    /// Sparar verifikations-id för överföring av personalskatt (2710) och arbetsgivaravgift (2731) till 1630.
    pub fn markera_skatt_overford(
        &self,
        foretag_id: i64,
        korning_id: i64,
        skatt_verifikation_id: i64,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Bokford {
            return Err(AnstalldFel::Konflikt(
                "Lönekörningen måste vara bokförd innan skatt och avgifter förs över till 1630"
                    .into(),
            ));
        }
        if korning.korning.skatt_verifikation_id.is_some() {
            return Err(AnstalldFel::Konflikt(
                "Skatt och arbetsgivaravgifter är redan överförda till 1630".into(),
            ));
        }
        self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE lonekorningar
                 SET skatt_verifikation_id = ?1, uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?2 AND id = ?3 AND status = 'bokford'",
                params![skatt_verifikation_id, foretag_id, korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Markerar en bokförd körning som rättad (när dess verifikation rättats i Grundbok),
    /// vilket låter företaget skapa en ny lönekörning för samma månad.
    pub fn markera_rattad(
        &self,
        foretag_id: i64,
        korning_id: i64,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Bokford {
            return Err(AnstalldFel::Konflikt(
                "Bara en bokförd körning kan markeras som rättad".into(),
            ));
        }
        self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE lonekorningar
                 SET rattad = 1, uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?1 AND id = ?2 AND status = 'bokford'",
                params![foretag_id, korning_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        self.hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Summerar bokförd, ej rättad bruttolön, skatt och nettolön för en anställd hittills under året
    /// (t.o.m. angiven månad). Rättade månader räknas inte med.
    pub fn ackumulerat_for_anstalld(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
        ar: i32,
        tom_manad: u32,
    ) -> Result<(i64, i64, i64), AnstalldFel> {
        self.med_anslutning(|conn| {
            conn.query_row(
                "SELECT COALESCE(SUM(r.brutto_ore), 0),
                        COALESCE(SUM(r.skatt_ore), 0),
                        COALESCE(SUM(r.netto_ore), 0)
                 FROM lonekorning_rader r
                 JOIN lonekorningar k ON k.id = r.korning_id
                 WHERE k.foretag_id = ?1
                   AND r.anstalld_id = ?2
                   AND k.ar = ?3
                   AND k.manad <= ?4
                   AND k.status = 'bokford'
                   AND k.rattad = 0",
                params![foretag_id, anstalld_id, ar, tom_manad as i64],
                |rad| Ok((rad.get(0)?, rad.get(1)?, rad.get(2)?)),
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })
    }

    /// Bygger underlag för lönebesked för alla anställda i en bokförd lönekörning.
    /// Nekar om körningen inte är bokförd.
    pub fn bygg_lonebesked(
        &self,
        foretag_id: i64,
        korning_id: i64,
        arbetsgivare: &str,
        orgnr: &str,
    ) -> Result<Vec<(i64, crate::pdf::LonebeskedData)>, AnstalldFel> {
        let k = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if k.korning.status != KorningStatus::Bokford {
            return Err(AnstalldFel::Konflikt(
                "Lönebesked skapas först när körningen är bokförd".into(),
            ));
        }
        let mut lista = Vec::with_capacity(k.rader.len());
        for rad in &k.rader {
            let (ack_brutto, ack_skatt, ack_netto) = self.ackumulerat_for_anstalld(
                foretag_id,
                rad.anstalld_id,
                k.korning.ar,
                k.korning.manad,
            )?;
            lista.push((
                rad.id,
                crate::pdf::LonebeskedData {
                    arbetsgivare: arbetsgivare.to_string(),
                    orgnr: orgnr.to_string(),
                    ar: k.korning.ar,
                    manad: k.korning.manad,
                    utbetalningsdag: k.korning.utbetalningsdag.clone(),
                    anstalld_namn: rad.anstalld_namn.clone(),
                    brutto_ore: rad.brutto_ore,
                    skatt_ore: rad.skatt_ore,
                    netto_ore: rad.netto_ore,
                    arbetsgivaravgift_ore: rad.arbetsgivaravgift_ore,
                    avgift_text: rad.avgift_text.clone(),
                    ack_brutto_ore: ack_brutto,
                    ack_skatt_ore: ack_skatt,
                    ack_netto_ore: ack_netto,
                },
            ));
        }
        Ok(lista)
    }
}

fn sammanstall_korning(korning: Lonekorning, rader: Vec<LonekorningRad>) -> LonekorningMedRader {
    let summa_brutto_ore = rader.iter().map(|r| r.brutto_ore).sum();
    let summa_skatt_ore = rader.iter().map(|r| r.skatt_ore).sum();
    let summa_arbetsgivaravgift_ore = rader.iter().map(|r| r.arbetsgivaravgift_ore).sum();
    let summa_netto_ore = rader.iter().map(|r| r.netto_ore).sum();
    LonekorningMedRader {
        korning,
        rader,
        summa_brutto_ore,
        summa_skatt_ore,
        summa_arbetsgivaravgift_ore,
        summa_netto_ore,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;

    fn lagg_till(db: &Db, foretag_id: i64, namn: &str, pnr: &str, lon_kr: i64, skatt_kr: i64) -> i64 {
        db.skapa_anstalld(
            foretag_id,
            &AnstalldInmatning {
                namn: namn.into(),
                personnummer: pnr.into(),
                manadslon_kr: lon_kr,
                skatteavdrag_kr: skatt_kr,
                lonekonto: 7210,
            },
        )
        .unwrap()
        .id
    }

    #[test]
    fn tre_steg_andring_i_utkast_och_last_nar_bokford() {
        let db = Db::i_minnet().unwrap();
        let a_id = lagg_till(&db, 1, "Anna Ordinarie", "19850101-1236", 40_000, 11_000);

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
        assert_eq!(k.korning.status, KorningStatus::Utkast);
        assert_eq!(k.korning.utbetalningsdag, "2026-05-25");
        assert_eq!(k.summa_brutto_ore, 4_000_000);
        assert_eq!(k.summa_skatt_ore, 1_100_000);
        assert_eq!(k.summa_netto_ore, 2_900_000);
        assert_eq!(k.summa_arbetsgivaravgift_ore, 1_256_800);

        // Ändra lön och skatt i utkast
        let rad_id = k.rader[0].id;
        let andrad = db
            .uppdatera_lonekorning_rad(
                1,
                k.korning.id,
                rad_id,
                &UppdateraRadInmatning {
                    brutto_kr: 50_000,
                    skatt_kr: 15_000,
                },
            )
            .unwrap();
        assert_eq!(andrad.summa_brutto_ore, 5_000_000);
        assert_eq!(andrad.summa_netto_ore, 3_500_000);
        assert_eq!(andrad.summa_arbetsgivaravgift_ore, 1_571_000);

        // Kan inte bokföra direkt från utkast
        assert!(matches!(
            db.markera_bokford(1, k.korning.id, None, None).unwrap_err(),
            AnstalldFel::Konflikt(_)
        ));

        // Granska -> kan inte längre ändra rad utan att gå tillbaka till utkast
        let granskad = db.markera_granskad(1, k.korning.id).unwrap();
        assert_eq!(granskad.korning.status, KorningStatus::Granskad);
        assert!(matches!(
            db.uppdatera_lonekorning_rad(
                1,
                k.korning.id,
                rad_id,
                &UppdateraRadInmatning {
                    brutto_kr: 45_000,
                    skatt_kr: 12_000,
                },
            )
            .unwrap_err(),
            AnstalldFel::Konflikt(_)
        ));

        // Bokför -> låst, och den anställde får har_bokford_lon = true
        let bokford = db
            .markera_bokford(1, k.korning.id, Some(42), Some("A42"))
            .unwrap();
        assert_eq!(bokford.korning.status, KorningStatus::Bokford);
        assert_eq!(bokford.korning.verifikation_id, Some(42));
        assert!(db.hamta_anstalld(1, a_id).unwrap().unwrap().har_bokford_lon);

        // Låst: går inte att ändra, backa till utkast eller ta bort
        assert!(matches!(
            db.aterga_till_utkast(1, k.korning.id).unwrap_err(),
            AnstalldFel::Konflikt(_)
        ));
        assert!(matches!(
            db.ta_bort_lonekorning(1, k.korning.id).unwrap_err(),
            AnstalldFel::Konflikt(_)
        ));
    }

    #[test]
    fn tva_korningar_for_samma_manad_nekas() {
        let db = Db::i_minnet().unwrap();
        lagg_till(&db, 1, "Anna", "19850101-1236", 40_000, 11_000);

        db.skapa_lonekorning(
            1,
            &NyLonekorning {
                ar: 2026,
                manad: 5,
                utbetalningsdag: None,
            },
        )
        .unwrap();

        let err = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 5,
                    utbetalningsdag: None,
                },
            )
            .unwrap_err();
        assert!(matches!(err, AnstalldFel::Konflikt(_)));
    }

    #[test]
    fn anstalld_som_borjar_eller_slutar_mellan_manader() {
        let db = Db::i_minnet().unwrap();
        let a1 = lagg_till(&db, 1, "Första", "19850101-1236", 40_000, 11_000);

        // Maj: bara Första finns
        let maj = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 5,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        assert_eq!(maj.rader.len(), 1);
        assert_eq!(maj.rader[0].anstalld_namn, "Första");

        // Inför juni: Första slutar, Andra börjar
        db.avsluta_anstalld(1, a1).unwrap();
        lagg_till(&db, 1, "Andra", "19900375-1238", 35_000, 9_500);

        let juni = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 6,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        assert_eq!(juni.rader.len(), 1);
        assert_eq!(juni.rader[0].anstalld_namn, "Andra");

        // Maj-körningen är oförändrad
        let maj_igen = db.hamta_lonekorning(1, maj.korning.id).unwrap().unwrap();
        assert_eq!(maj_igen.rader.len(), 1);
        assert_eq!(maj_igen.rader[0].anstalld_namn, "Första");
    }

    #[test]
    fn saknade_avgiftssatser_stoppar_korningen() {
        let db = Db::i_minnet().unwrap();
        lagg_till(&db, 1, "Anna", "19850101-1236", 40_000, 11_000);

        let err = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2030,
                    manad: 1,
                    utbetalningsdag: None,
                },
            )
            .unwrap_err();
        assert!(matches!(err, AnstalldFel::Validering(_)));
    }

    #[test]
    fn lonebesked_kraver_bokford_oforandrat_och_korrekta_arssummor_efter_rattelse() {
        let db = Db::i_minnet().unwrap();
        let a_id = lagg_till(&db, 1, "Åsa Ängström", "19850101-1236", 40_000, 11_000);

        // Januari: bokförs med 40 000 kr
        let jan = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 1,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        // Nekas innan körningen är bokförd
        assert!(matches!(
            db.bygg_lonebesked(1, jan.korning.id, "Test AB", "556123-4567")
                .unwrap_err(),
            AnstalldFel::Konflikt(_)
        ));
        db.markera_granskad(1, jan.korning.id).unwrap();
        db.markera_bokford(1, jan.korning.id, Some(1), Some("A1"))
            .unwrap();

        // Februari försök 1: bokförs felaktigt med 40 000 kr, sedan rättas den!
        let feb_fel = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 2,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        db.markera_granskad(1, feb_fel.korning.id).unwrap();
        db.markera_bokford(1, feb_fel.korning.id, Some(2), Some("A2"))
            .unwrap();
        db.markera_rattad(1, feb_fel.korning.id).unwrap();

        // Februari försök 2 (ny körning efter rättelse): 45 000 kr, skatt 12 000 kr
        let feb_ratt = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 2,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        db.uppdatera_lonekorning_rad(
            1,
            feb_ratt.korning.id,
            feb_ratt.rader[0].id,
            &UppdateraRadInmatning {
                brutto_kr: 45_000,
                skatt_kr: 12_000,
            },
        )
        .unwrap();
        db.markera_granskad(1, feb_ratt.korning.id).unwrap();
        db.markera_bokford(1, feb_ratt.korning.id, Some(3), Some("A3"))
            .unwrap();

        // Ändra den anställdes namn och lön EFTER bokföring -> befintliga lönebesked ska inte ändras!
        db.uppdatera_anstalld(
            1,
            a_id,
            &AnstalldInmatning {
                namn: "Nytt Namn".into(),
                personnummer: "19850101-1236".into(),
                manadslon_kr: 99_000,
                skatteavdrag_kr: 30_000,
                lonekonto: 7210,
            },
        )
        .unwrap();

        let besked_feb = db
            .bygg_lonebesked(1, feb_ratt.korning.id, "Åkersberga AB", "556123-4567")
            .unwrap();
        assert_eq!(besked_feb.len(), 1);
        let (_, b) = &besked_feb[0];
        assert_eq!(b.anstalld_namn, "Åsa Ängström");
        assert_eq!(b.brutto_ore, 4_500_000);
        // Ackumulerat = Jan (40 000) + Feb rätt (45 000) = 85 000 kr (rättad feb 40 000 räknas INTE med!)
        assert_eq!(b.ack_brutto_ore, 8_500_000);
        assert_eq!(b.ack_skatt_ore, 2_300_000);
        assert_eq!(b.ack_netto_ore, 6_200_000);
    }
}
