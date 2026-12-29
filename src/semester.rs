//! Semesterberäkningar enligt Semesterlagen (1977:480):
//! - Intjänade betalda semesterdagar avrundas alltid uppåt till närmaste heltal (7 § SemL).
//! - Sammalöneregeln för månadsavlönade: semestertillägg 0,43 % av månadslönen per betald semesterdag (16 a § SemL).
//! - Semesterersättning vid avslut (månadsavlönad): 4,6 % + 0,43 % = 5,03 % av månadslönen per kvarvarande dag (16 a & 29 §§ SemL).
//! - Procentregeln: 12 % av semesterlönegrundande lön (16 b § SemL).
//! - Semesterlöneskuld (konto 2920) och beräknade sociala avgifter (konto 2941).

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::anstalld::AnstalldFel;
use crate::avgift::berakna_arbetsgivaravgift;
use crate::db::Db;
use crate::lonekorning::{KorningStatus, LonekorningMedRader};

/// Lagstadgad miniminivå för semestertillägg enligt sammalöneregeln (0,43 % = 43/10 000).
pub const SEMESTERTILLAGG_BPS: i64 = 43;
/// Lagstadgad daglön vid sammalöneregeln (4,6 % = 460/10 000).
pub const DAGLON_BPS: i64 = 460;
/// Sammanlagd semesterersättning per kvarvarande betald dag vid avslut (4,6 % + 0,43 % = 5,03 %).
pub const SLUTLON_DAG_BPS: i64 = DAGLON_BPS + SEMESTERTILLAGG_BPS;
/// Procentregeln enligt 16 b § Semesterlagen (12 %).
pub const PROCENTREGEL_PROCENT: i64 = 12;

/// Beräknar antal intjänade betalda semesterdagar under ett intjänandeår (7 § Semesterlagen).
/// Avrundas alltid uppåt till närmaste heltal.
pub fn berakna_intjanade_dagar(anstallningsdagar: u32, dagar_i_aret: u32, semesterratt: i32) -> i32 {
    if anstallningsdagar == 0 || dagar_i_aret == 0 || semesterratt <= 0 {
        return 0;
    }
    let dagar = anstallningsdagar.min(dagar_i_aret) as u64;
    let total = dagar_i_aret as u64;
    let ratt = semesterratt as u64;
    // Heltals-ceil: (dagar * ratt + total - 1) / total
    ((dagar * ratt).div_ceil(total)) as i32
}

/// Semestertillägg i ören enligt sammalöneregeln (0,43 % av månadslönen per dag).
pub fn berakna_semestertillagg_ore(manadslon_ore: i64, dagar: i32) -> i64 {
    if manadslon_ore <= 0 || dagar <= 0 {
        return 0;
    }
    (manadslon_ore * SEMESTERTILLAGG_BPS * i64::from(dagar)) / 10_000
}

/// Semesterersättning i ören vid anställningens upphörande (5,03 % av månadslönen per kvarvarande dag).
pub fn berakna_semesterersattning_slutlon_ore(manadslon_ore: i64, kvarvarande_dagar: i32) -> i64 {
    if manadslon_ore <= 0 || kvarvarande_dagar <= 0 {
        return 0;
    }
    (manadslon_ore * SLUTLON_DAG_BPS * i64::from(kvarvarande_dagar)) / 10_000
}

/// Semesterersättning i ören enligt 12 %-regeln (t.ex. timlön eller rörlig lön).
pub fn berakna_semesterersattning_procent_ore(grund_lon_ore: i64) -> i64 {
    if grund_lon_ore <= 0 {
        return 0;
    }
    (grund_lon_ore * PROCENTREGEL_PROCENT) / 100
}

/// Indata för att uppdatera en anställds semestersaldo.
#[derive(Debug, Clone, Deserialize)]
pub struct UppdateraSemesterInmatning {
    pub semesterratt_dagar: i32,
    pub intjanade_semesterdagar: i32,
    pub sparade_semesterdagar: i32,
    pub uttagna_semesterdagar: i32,
}

/// Indata för att registrera semesterdagar eller slutlön-semesterersättning på en rad i ett utkast.
#[derive(Debug, Clone, Deserialize)]
pub struct RadSemesterInmatning {
    #[serde(default)]
    pub semesterdagar: i32,
    #[serde(default)]
    pub semesterersattning_dagar: i32,
}

/// Beräknad semesterlöneskuld för en enskild anställd.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SemesterSkuldRad {
    pub anstalld_id: i64,
    pub anstalld_namn: String,
    pub ar_aktiv: bool,
    pub semesterratt_dagar: i32,
    pub intjanade_dagar: i32,
    pub sparade_dagar: i32,
    pub uttagna_dagar: i32,
    pub kvarvarande_dagar: i32,
    /// Skuld för semesterlön (konto 2920) i ören.
    pub skuld_lon_ore: i64,
    /// Beräknade upplupna sociala avgifter (konto 2941) i ören.
    pub skuld_sociala_ore: i64,
    pub total_skuld_ore: i64,
}

/// Samlad semesterlöneskuld för hela företaget.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SemesterSkuldOversikt {
    pub ar: i32,
    pub manad: u32,
    pub rader: Vec<SemesterSkuldRad>,
    /// Summa semesterlöneskuld (konto 2920) i ören.
    pub summa_skuld_lon_ore: i64,
    /// Summa beräknade sociala avgifter (konto 2941) i ören.
    pub summa_skuld_sociala_ore: i64,
    pub summa_total_skuld_ore: i64,
}

impl Db {
    /// Uppdaterar semesterrätt, intjänade, sparade och uttagna semesterdagar för en anställd.
    pub fn uppdatera_semestersaldo(
        &self,
        foretag_id: i64,
        anstalld_id: i64,
        inmatning: &UppdateraSemesterInmatning,
    ) -> Result<crate::anstalld::Anstalld, AnstalldFel> {
        if inmatning.semesterratt_dagar < 25 {
            return Err(AnstalldFel::Validering(
                "Lagstadgad semesterrätt är minst 25 dagar per år".into(),
            ));
        }
        if inmatning.intjanade_semesterdagar < 0
            || inmatning.sparade_semesterdagar < 0
            || inmatning.uttagna_semesterdagar < 0
        {
            return Err(AnstalldFel::Validering(
                "Semesterdagar kan inte vara negativa".into(),
            ));
        }
        let n = self.med_anslutning(|conn| {
            conn.execute(
                "UPDATE anstallda
                 SET semesterratt_dagar = ?1,
                     intjanade_semesterdagar = ?2,
                     sparade_semesterdagar = ?3,
                     uttagna_semesterdagar = ?4,
                     uppdaterad_vid = datetime('now')
                 WHERE foretag_id = ?5 AND id = ?6",
                params![
                    inmatning.semesterratt_dagar,
                    inmatning.intjanade_semesterdagar,
                    inmatning.sparade_semesterdagar,
                    inmatning.uttagna_semesterdagar,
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

    /// Registrerar uttagna semesterdagar (semestertillägg) och/eller semesterersättning vid avslut
    /// på en rad i ett lönekörningsutkast och räknar om brutto, arbetsgivaravgift och netto.
    pub fn uppdatera_rad_semester(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
        inmatning: &RadSemesterInmatning,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        if inmatning.semesterdagar < 0 || inmatning.semesterersattning_dagar < 0 {
            return Err(AnstalldFel::Validering(
                "Antal semesterdagar kan inte vara negativt".into(),
            ));
        }
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Utkast {
            return Err(AnstalldFel::Konflikt(
                "Semester kan bara ändras så länge lönekörningen är ett utkast".into(),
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
        let kvar = anstalld.kvarvarande_semesterdagar();
        if inmatning.semesterdagar + inmatning.semesterersattning_dagar > kvar {
            return Err(AnstalldFel::Validering(format!(
                "Den anställde har bara {kvar} kvarvarande betalda semesterdagar"
            )));
        }

        let tillagg_ore =
            berakna_semestertillagg_ore(anstalld.manadslon_ore, inmatning.semesterdagar);
        let ersattning_ore = berakna_semesterersattning_slutlon_ore(
            anstalld.manadslon_ore,
            inmatning.semesterersattning_dagar,
        );
        let ny_brutto_ore = rad.grund_brutto_ore + tillagg_ore + ersattning_ore;
        if rad.skatt_ore > ny_brutto_ore {
            return Err(AnstalldFel::Validering(
                "Skatteavdraget överstiger den nya bruttolönen".into(),
            ));
        }
        let avgift = berakna_arbetsgivaravgift(
            korning.korning.ar,
            korning.korning.manad,
            rad.fodelsear,
            ny_brutto_ore,
        )
        .map_err(AnstalldFel::Validering)?;
        let netto_ore = ny_brutto_ore - rad.skatt_ore;

        self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            tx.execute(
                "UPDATE lonekorning_rader
                 SET semesterdagar = ?1,
                     semestertillagg_ore = ?2,
                     semesterersattning_dagar = ?3,
                     semesterersattning_ore = ?4,
                     brutto_ore = ?5,
                     arbetsgivaravgift_ore = ?6,
                     netto_ore = ?7,
                     avgift_text = ?8
                 WHERE id = ?9 AND korning_id = ?10",
                params![
                    inmatning.semesterdagar,
                    tillagg_ore,
                    inmatning.semesterersattning_dagar,
                    ersattning_ore,
                    ny_brutto_ore,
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

    /// Beräknar företagets totala semesterlöneskuld (konto 2920 + sociala avgifter 2941).
    pub fn berakna_semesterloneskuld(
        &self,
        foretag_id: i64,
        ar: i32,
        manad: u32,
    ) -> Result<SemesterSkuldOversikt, AnstalldFel> {
        let anstallda = self.lista_anstallda(foretag_id)?;
        let mut rader = Vec::new();
        let mut summa_lon = 0;
        let mut summa_soc = 0;

        for a in anstallda {
            let kvar = a.kvarvarande_semesterdagar();
            if !a.ar_aktiv() && kvar <= 0 {
                continue;
            }
            let skuld_lon_ore = berakna_semesterersattning_slutlon_ore(a.manadslon_ore, kvar);
            let skuld_sociala_ore = if skuld_lon_ore > 0 {
                berakna_arbetsgivaravgift(ar, manad, a.personnummer.fodelsear(), skuld_lon_ore)
                    .map_err(AnstalldFel::Validering)?
                    .avgift_ore
            } else {
                0
            };
            summa_lon += skuld_lon_ore;
            summa_soc += skuld_sociala_ore;
            rader.push(SemesterSkuldRad {
                anstalld_id: a.id,
                anstalld_namn: a.namn.clone(),
                ar_aktiv: a.ar_aktiv(),
                semesterratt_dagar: a.semesterratt_dagar,
                intjanade_dagar: a.intjanade_semesterdagar,
                sparade_dagar: a.sparade_semesterdagar,
                uttagna_dagar: a.uttagna_semesterdagar,
                kvarvarande_dagar: kvar,
                skuld_lon_ore,
                skuld_sociala_ore,
                total_skuld_ore: skuld_lon_ore + skuld_sociala_ore,
            });
        }

        Ok(SemesterSkuldOversikt {
            ar,
            manad,
            rader,
            summa_skuld_lon_ore: summa_lon,
            summa_skuld_sociala_ore: summa_soc,
            summa_total_skuld_ore: summa_lon + summa_soc,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;
    use crate::lonekorning::NyLonekorning;

    #[test]
    fn intjanade_dagar_avrundas_alltid_uppat() {
        // 180 / 365 * 25 = 12,328 -> 13 dagar enligt 7 § SemL
        assert_eq!(berakna_intjanade_dagar(180, 365, 25), 13);
        // Helt år -> 25 dagar
        assert_eq!(berakna_intjanade_dagar(365, 365, 25), 25);
        // 1 dag -> 1 dag
        assert_eq!(berakna_intjanade_dagar(1, 365, 25), 1);
    }

    #[test]
    fn semestertillagg_slutlon_och_procentregel() {
        // 40 000 kr * 0,43 % * 5 dagar = 860 kr = 86 000 öre
        assert_eq!(berakna_semestertillagg_ore(4_000_000, 5), 86_000);
        // Slutlön: 40 000 kr * 5,03 % * 10 dagar = 20 120 kr = 2 012 000 öre
        assert_eq!(berakna_semesterersattning_slutlon_ore(4_000_000, 10), 2_012_000);
        // 12 % av 20 000 kr = 2 400 kr = 240 000 öre
        assert_eq!(berakna_semesterersattning_procent_ore(2_000_000), 240_000);
    }

    #[test]
    fn semestertillagg_pa_korning_dras_fran_saldo_vid_bokforing_och_skuld_beraknas() {
        let db = Db::i_minnet().unwrap();
        let a = db
            .skapa_anstalld(
                1,
                &AnstalldInmatning {
                    namn: "Anna Semester".into(),
                    personnummer: "19850101-1236".into(),
                    manadslon_kr: 40_000,
                    skatteavdrag_kr: 11_000,
                    lonekonto: 7210,
                },
            )
            .unwrap();
        assert_eq!(a.kvarvarande_semesterdagar(), 25);

        let k = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 7,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        let rad_id = k.rader[0].id;

        // 5 semesterdagar -> +860 kr semestertillägg
        let uppd = db
            .uppdatera_rad_semester(
                1,
                k.korning.id,
                rad_id,
                &RadSemesterInmatning {
                    semesterdagar: 5,
                    semesterersattning_dagar: 0,
                },
            )
            .unwrap();
        assert_eq!(uppd.rader[0].semestertillagg_ore, 86_000);
        assert_eq!(uppd.rader[0].brutto_ore, 4_086_000);

        // Bokför -> uttagna_semesterdagar ökar med 5 -> 20 dagar kvar
        db.markera_granskad(1, k.korning.id).unwrap();
        db.markera_bokford(1, k.korning.id, Some(1), Some("A1"))
            .unwrap();
        let a_efter = db.hamta_anstalld(1, a.id).unwrap().unwrap();
        assert_eq!(a_efter.uttagna_semesterdagar, 5);
        assert_eq!(a_efter.kvarvarande_semesterdagar(), 20);

        // Semesterlöneskuld för 20 kvarvarande dagar: 40 000 * 5,03 % * 20 = 40 240 kr
        let skuld = db.berakna_semesterloneskuld(1, 2026, 7).unwrap();
        assert_eq!(skuld.summa_skuld_lon_ore, 4_024_000);
        // Sociala avgifter 31,42 % på 40 240 kr = 12 643 kr
        assert_eq!(skuld.summa_skuld_sociala_ore, 1_264_300);
    }
}
