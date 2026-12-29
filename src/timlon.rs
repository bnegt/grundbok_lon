//! Timlön och semesterersättning på timlön enligt 16 b § Semesterlagen (minst 12 %).
//!
//! Semesterersättning redovisas alltid separat från grundlönen och får aldrig bakas in
//! i timlönen.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::anstalld::{Anstalld, AnstalldFel};
use crate::avgift::berakna_arbetsgivaravgift;
use crate::db::Db;
use crate::lonekorning::{KorningStatus, LonekorningMedRader};
use crate::semester::PROCENTREGEL_PROCENT;

/// Indata för att ställa om en anställd till timlön.
#[derive(Debug, Clone, Deserialize)]
pub struct KonfigureraTimlonInmatning {
    /// Timlön i ören (t.ex. 25000 = 250,00 kr/tim).
    pub timlon_ore: i64,
}

/// Indata för att registrera arbetade timmar på en rad i ett lönekörningsutkast.
#[derive(Debug, Clone, Deserialize)]
pub struct TimlonRadInmatning {
    /// Arbetade timmar i hundradelar (t.ex. 16000 = 160,00 timmar, 1250 = 12,50 timmar).
    pub arbetade_timmar_hundradelar: i64,
    /// Semesterersättning i procent (standard och lagstadgat minimum 12 %).
    #[serde(default)]
    pub semester_procent: Option<i64>,
    /// Valfritt skatteavdrag i hela kronor för denna månad.
    #[serde(default)]
    pub skatt_kr: Option<i64>,
}

/// Beräknad timlön och separat semesterersättning i ören.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimlonBerakning {
    pub grund_brutto_ore: i64,
    pub semesterersattning_ore: i64,
    pub total_brutto_ore: i64,
}

/// Beräknar timlön och separat semesterersättning (minst 12 % enligt 16 b § Semesterlagen).
pub fn berakna_timlon(
    timlon_ore: i64,
    arbetade_timmar_hundradelar: i64,
    semester_procent: i64,
) -> Result<TimlonBerakning, AnstalldFel> {
    if timlon_ore <= 0 {
        return Err(AnstalldFel::Validering(
            "Timlön måste vara större än 0".into(),
        ));
    }
    if !(0..=74_400).contains(&arbetade_timmar_hundradelar) {
        return Err(AnstalldFel::Validering(
            "Arbetade timmar måste vara mellan 0 och 744 timmar per månad".into(),
        ));
    }
    if !(PROCENTREGEL_PROCENT..=25).contains(&semester_procent) {
        return Err(AnstalldFel::Validering(
            "Semesterersättning på timlön måste vara minst 12 % enligt Semesterlagen".into(),
        ));
    }
    let grund_brutto_ore = (timlon_ore * arbetade_timmar_hundradelar) / 100;
    let semesterersattning_ore = (grund_brutto_ore * semester_procent) / 100;
    Ok(TimlonBerakning {
        grund_brutto_ore,
        semesterersattning_ore,
        total_brutto_ore: grund_brutto_ore + semesterersattning_ore,
    })
}

impl Db {
    /// Ställer om en anställd till timlön med angiven timlön i ören.
    pub fn konfigurera_timlon(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
        inmatning: &KonfigureraTimlonInmatning,
    ) -> Result<Anstalld, AnstalldFel> {
        if inmatning.timlon_ore <= 0 {
            return Err(AnstalldFel::Validering(
                "Timlön måste vara större än 0".into(),
            ));
        }
        let n = self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE anstallda
                 SET loneform = 'timme',
                     timlon_ore = ?1,
                     manadslon_ore = 0,
                     uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?2 AND id = ?3",
                params![inmatning.timlon_ore, foretag_id, anstalld_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;
        if n == 0 {
            return Err(AnstalldFel::HittadesInte);
        }
        self.hamta_anstalld(foretag_id, anstalld_id)?
            .ok_or(AnstalldFel::HittadesInte)
    }

    /// Registrerar arbetade timmar för en timavlönad anställd i ett lönekörningsutkast
    /// och räknar ut grundlön, separat semesterersättning (minst 12 %), arbetsgivaravgift och netto.
    pub fn registrera_arbetade_timmar(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
        inmatning: &TimlonRadInmatning,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Utkast {
            return Err(AnstalldFel::Konflikt(
                "Arbetade timmar kan bara ändras så länge lönekörningen är ett utkast".into(),
            ));
        }
        let rad = korning
            .rader
            .iter()
            .find(|r| r.id == rad_id)
            .ok_or(AnstalldFel::HittadesInte)?;
        if rad.loneform != "timme" {
            return Err(AnstalldFel::Validering(
                "Den anställde är månadsavlönad, inte timavlönad".into(),
            ));
        }

        let procent = inmatning.semester_procent.unwrap_or(PROCENTREGEL_PROCENT);
        let berakning = berakna_timlon(
            rad.timlon_ore,
            inmatning.arbetade_timmar_hundradelar,
            procent,
        )?;

        let ny_skatt_ore = match inmatning.skatt_kr {
            Some(kr) if kr < 0 => {
                return Err(AnstalldFel::Validering(
                    "Skatteavdrag kan inte vara negativt".into(),
                ));
            }
            Some(kr) => kr
                .checked_mul(100)
                .ok_or_else(|| AnstalldFel::Validering("Ogiltigt skatteavdrag".into()))?,
            None => rad.skatt_ore.min(berakning.total_brutto_ore),
        };
        if ny_skatt_ore > berakning.total_brutto_ore {
            return Err(AnstalldFel::Validering(
                "Skatteavdraget kan inte vara större än bruttolönen".into(),
            ));
        }

        let avgift = berakna_arbetsgivaravgift(
            korning.korning.ar,
            korning.korning.manad,
            rad.fodelsear,
            berakning.total_brutto_ore,
        )
        .map_err(AnstalldFel::Validering)?;
        let netto_ore = berakning.total_brutto_ore - ny_skatt_ore;

        self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            tx.execute(
                "UPDATE lonekorning_rader
                 SET arbetade_timmar_hundradelar = ?1,
                     grund_brutto_ore = ?2,
                     semesterersattning_ore = ?3,
                     brutto_ore = ?4,
                     skatt_ore = ?5,
                     arbetsgivaravgift_ore = ?6,
                     netto_ore = ?7,
                     avgift_text = ?8
                 WHERE id = ?9 AND korning_id = ?10",
                params![
                    inmatning.arbetade_timmar_hundradelar,
                    berakning.grund_brutto_ore,
                    berakning.semesterersattning_ore,
                    berakning.total_brutto_ore,
                    ny_skatt_ore,
                    avgift.avgift_ore,
                    netto_ore,
                    avgift.text,
                    rad_id,
                    korning_id,
                ],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;
    use crate::lonekorning::NyLonekorning;

    #[test]
    fn timlon_med_separat_semesterersattning_minst_12_procent() {
        // 250 kr/tim * 100,50 tim = 25 125 kr + 12 % semesterersättning (3 015 kr) = 28 140 kr
        let b = berakna_timlon(25_000, 10_050, 12).unwrap();
        assert_eq!(b.grund_brutto_ore, 2_512_500);
        assert_eq!(b.semesterersattning_ore, 301_500);
        assert_eq!(b.total_brutto_ore, 2_814_000);

        // Under 12 % nekas enligt Semesterlagen
        assert!(berakna_timlon(25_000, 10_000, 11).is_err());
    }

    #[test]
    fn registrerar_timmar_pa_korning_och_raknar_arbetsgivaravgift() {
        let db = Db::i_minnet().unwrap();
        let a = db
            .skapa_anstalld(
                1,
                &AnstalldInmatning {
                    namn: "Tim Anstalld".into(),
                    personnummer: "19850101-1236".into(),
                    manadslon_kr: 0,
                    skatteavdrag_kr: 0,
                    lonekonto: 7010,
                },
            )
            .unwrap();
        db.konfigurera_timlon(1, a.id, &KonfigureraTimlonInmatning { timlon_ore: 20_000 })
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
        assert_eq!(k.rader[0].loneform, "timme");
        assert_eq!(k.rader[0].brutto_ore, 0);

        // 100 timmar * 200 kr = 20 000 kr + 12 % (2 400 kr) = 22 400 kr
        let uppd = db
            .registrera_arbetade_timmar(
                1,
                k.korning.id,
                k.rader[0].id,
                &TimlonRadInmatning {
                    arbetade_timmar_hundradelar: 10_000,
                    semester_procent: None,
                    skatt_kr: Some(6_000),
                },
            )
            .unwrap();
        assert_eq!(uppd.rader[0].grund_brutto_ore, 2_000_000);
        assert_eq!(uppd.rader[0].semesterersattning_ore, 240_000);
        assert_eq!(uppd.rader[0].brutto_ore, 2_240_000);
        assert_eq!(uppd.rader[0].netto_ore, 1_640_000);
        // 22 400 * 31,42 % = 7 038,08 -> 7 038 kr
        assert_eq!(uppd.rader[0].arbetsgivaravgift_ore, 703_800);
    }
}
