//! Siffror till arbetsgivardeklarationen (AGI) per månad.
//!
//! Följer Skatteverkets tekniska beskrivning:
//! - Individuppgift per anställd: ruta 011 (kontant bruttolön) och ruta 001 (avdragen preliminärskatt).
//! - Huvuduppgift totalt: ruta 487 (summa arbetsgivaravgifter) och ruta 497 (summa skatteavdrag).
//! - Avrundning: underlag summeras per avgiftsgrupp (ordinarie, ung nedsatt, äldre, 0 %) i hela kronor,
//!   varje grupps avgift avrundas nedåt till hela kronor innan summering till ruta 487.
//! - Eventuell avrundningsskillnad mot det bokförda beloppet (summan per anställd) redovisas tydligt.
//! - Sista inlämnings- och betalningsdag: normalt den 12:e månaden efter (17:e i januari och augusti),
//!   flyttad till måndag om dagen infaller på lördag eller söndag.

use serde::{Deserialize, Serialize};

use crate::anstalld::AnstalldFel;
use crate::avgift::{berakna_arbetsgivaravgift, satser_for_ar};
use crate::db::Db;
use crate::lonekorning::KorningStatus;
use crate::personnummer::Personnummer;

/// Individuppgift för en anställd i arbetsgivardeklarationen.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgiIndivid {
    pub anstalld_id: i64,
    pub anstalld_namn: String,
    pub personnummer: Personnummer,
    /// Ruta 011: Kontant bruttolön i hela kronor.
    pub ruta_011_kr: i64,
    /// Ruta 012: Skattepliktiga förmåner utom bilförmån och drivmedel i hela kronor.
    pub ruta_012_kr: i64,
    /// Ruta 013: Bilförmån exkl. drivmedel i hela kronor.
    pub ruta_013_kr: i64,
    /// Ruta 042: Kryss för kostförmån.
    pub ruta_042_kost: bool,
    /// Ruta 001: Avdragen preliminärskatt i hela kronor.
    pub ruta_001_kr: i64,
    pub avgift_text: String,
}

/// Komplett AGI-sammanställning för en kalendermånad.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgiManad {
    pub ar: i32,
    pub manad: u32,
    pub sista_dag: String,
    pub har_loner: bool,
    pub korning_id: Option<i64>,
    pub individuppgifter: Vec<AgiIndivid>,
    /// Ruta 487: Summa arbetsgivaravgifter (beräknad per avgiftsgrupp enligt Skatteverket) i hela kronor.
    pub ruta_487_kr: i64,
    /// Ruta 497: Summa avdragen preliminärskatt i hela kronor.
    pub ruta_497_kr: i64,
    /// Totalt att betala till skattekontot (ruta 487 + ruta 497).
    pub summa_att_betala_kr: i64,
    /// Bokförda arbetsgivaravgifter (summa av individuellt avrundade avgifter i körningen) i hela kronor.
    pub bokford_avgift_kr: i64,
    /// Skillnad mellan ruta 487 och bokförda arbetsgivaravgifter (`ruta_487_kr - bokford_avgift_kr`).
    pub avrundningsdiff_avgift_kr: i64,
}

/// Sista inlämnings- och betalningsdag för arbetsgivardeklaration (AGI) för en utbetalningsmånad.
///
/// Normalt den 12:e månaden efter utbetalningsmånaden; för utbetalningsmånad december (inlämning i januari)
/// och juli (inlämning i augusti) gäller den 17:e. Infaller dagen på lördag eller söndag flyttas den till måndag.
pub fn agi_sista_dag(ar: i32, manad: u32) -> String {
    let (nasta_ar, nasta_manad) = if manad == 12 {
        (ar + 1, 1)
    } else {
        (ar, manad + 1)
    };
    let mut dag: u32 = match nasta_manad {
        1 | 8 => 17,
        _ => 12,
    };
    // Sakamotos algoritm: 0 = söndag, 1 = måndag, ..., 6 = lördag
    let veckodag = veckodag_sakamoto(nasta_ar, nasta_manad, dag);
    if veckodag == 6 {
        dag += 2; // Lördag -> måndag
    } else if veckodag == 0 {
        dag += 1; // Söndag -> måndag
    }
    format!("{nasta_ar:04}-{nasta_manad:02}-{dag:02}")
}

fn veckodag_sakamoto(ar: i32, manad: u32, dag: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if manad < 3 { ar - 1 } else { ar };
    ((y + y / 4 - y / 100 + y / 400 + T[(manad - 1) as usize] + dag as i32) % 7) as u32
}

impl Db {
    /// Beräknar AGI-siffror för en specifik månad utifrån bokförd, ej rättad lönekörning.
    /// För en månad utan bokförda löner returneras en noll-AGI med korrekt sista inlämningsdag.
    pub fn berakna_agi_manad(
        &self,
        foretag_id: i64,
        ar: i32,
        manad: u32,
    ) -> Result<AgiManad, AnstalldFel> {
        if !(1..=12).contains(&manad) {
            return Err(AnstalldFel::Validering("Ogiltig månad (1–12)".into()));
        }
        let sista_dag = agi_sista_dag(ar, manad);

        let korningar = self.lista_lonekorningar(foretag_id)?;
        let aktiv = korningar.into_iter().find(|k| {
            k.korning.ar == ar
                && k.korning.manad == manad
                && k.korning.status == KorningStatus::Bokford
                && !k.korning.rattad
        });

        let Some(k) = aktiv else {
            return Ok(AgiManad {
                ar,
                manad,
                sista_dag,
                har_loner: false,
                korning_id: None,
                individuppgifter: Vec::new(),
                ruta_487_kr: 0,
                ruta_497_kr: 0,
                summa_att_betala_kr: 0,
                bokford_avgift_kr: 0,
                avrundningsdiff_avgift_kr: 0,
            });
        };

        let satser = satser_for_ar(ar).map_err(AnstalldFel::Validering)?;

        let mut individuppgifter = Vec::with_capacity(k.rader.len());
        let mut ordinarie_underlag_kr: i64 = 0;
        let mut ung_underlag_kr: i64 = 0;
        let mut aldre_underlag_kr: i64 = 0;
        let mut ruta_497_kr: i64 = 0;

        for rad in &k.rader {
            let ruta_011_kr = rad.brutto_ore / 100;
            let ruta_012_kr = rad.ovrig_forman_ore / 100;
            let ruta_013_kr = rad.bilforman_ore / 100;
            let ruta_001_kr = rad.skatt_ore / 100;
            ruta_497_kr += ruta_001_kr;

            let avgiftsunderlag_ore = rad.brutto_ore + rad.skattepliktig_forman_ore;
            let berakning =
                berakna_arbetsgivaravgift(ar, manad, rad.fodelsear, avgiftsunderlag_ore)
                    .map_err(AnstalldFel::Validering)?;
            ordinarie_underlag_kr += berakning.ordinarie_underlag_kr;
            ung_underlag_kr += berakning.ung_underlag_kr;
            aldre_underlag_kr += berakning.aldre_underlag_kr;

            individuppgifter.push(AgiIndivid {
                anstalld_id: rad.anstalld_id,
                anstalld_namn: rad.anstalld_namn.clone(),
                personnummer: rad.personnummer.clone(),
                ruta_011_kr,
                ruta_012_kr,
                ruta_013_kr,
                ruta_042_kost: rad.har_kostforman,
                ruta_001_kr,
                avgift_text: rad.avgift_text.clone(),
            });
        }

        // Skatteverkets tekniska beskrivning: räkna per avgiftsgrupp med bortfall av öretal före summering.
        let avgift_ord_kr = (ordinarie_underlag_kr * satser.ordinarie_bps) / 10_000;
        let avgift_aldre_kr = (aldre_underlag_kr * satser.aldre_bps) / 10_000;
        let avgift_ung_kr = match satser.ung {
            Some((_, _, _, _, ung_bps)) => (ung_underlag_kr * ung_bps) / 10_000,
            None => 0,
        };
        let ruta_487_kr = avgift_ord_kr + avgift_aldre_kr + avgift_ung_kr;
        let bokford_avgift_kr = k.summa_arbetsgivaravgift_ore / 100;
        let avrundningsdiff_avgift_kr = ruta_487_kr - bokford_avgift_kr;

        Ok(AgiManad {
            ar,
            manad,
            sista_dag,
            har_loner: true,
            korning_id: Some(k.korning.id),
            individuppgifter,
            ruta_487_kr,
            ruta_497_kr,
            summa_att_betala_kr: ruta_487_kr + ruta_497_kr,
            bokford_avgift_kr,
            avrundningsdiff_avgift_kr,
        })
    }

    /// Beräknar AGI-sammanställning för alla 12 månader under ett kalenderår.
    pub fn berakna_agi_ar(&self, foretag_id: i64, ar: i32) -> Result<Vec<AgiManad>, AnstalldFel> {
        let mut lista = Vec::with_capacity(12);
        for manad in 1..=12 {
            lista.push(self.berakna_agi_manad(foretag_id, ar, manad)?);
        }
        Ok(lista)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;
    use crate::lonekorning::{NyLonekorning, UppdateraRadInmatning};

    fn lagg_till(db: &Db, namn: &str, pnr: &str, lon_kr: i64, skatt_kr: i64) {
        db.skapa_anstalld(
            1,
            &AnstalldInmatning {
                namn: namn.into(),
                personnummer: pnr.into(),
                manadslon_kr: lon_kr,
                skatteavdrag_kr: skatt_kr,
                lonekonto: 7210,
            },
        )
        .unwrap();
    }

    #[test]
    fn sista_dag_foljer_skatteverkets_regler_inkl_helger() {
        // Utbetalningsmånad jan 2026 -> 12 feb 2026 (torsdag)
        assert_eq!(agi_sista_dag(2026, 1), "2026-02-12");
        // Utbetalningsmånad mar 2026 -> 12 apr 2026 är söndag -> måndag 13 apr 2026
        assert_eq!(agi_sista_dag(2026, 3), "2026-04-13");
        // Utbetalningsmånad jul 2026 -> 17 aug 2026 (måndag)
        assert_eq!(agi_sista_dag(2026, 7), "2026-08-17");
        // Utbetalningsmånad dec 2026 -> 17 jan 2027 är söndag -> måndag 18 jan 2027
        assert_eq!(agi_sista_dag(2026, 12), "2027-01-18");
    }

    #[test]
    fn flera_avgiftsgrupper_och_avrundningsdiff_mot_bokfort() {
        let db = Db::i_minnet().unwrap();
        // 2 unga (födda 2005) med 25 000 kr var i maj 2026 (20,81 %):
        // Per anställd: 25 000 * 20,81 % = 5 202,50 -> bokfört 5 202 kr var = 10 404 kr.
        // AGI på samlat underlag 50 000 kr: 50 000 * 20,81 % = 10 405 kr -> diff +1 kr!
        lagg_till(&db, "Ung Ett", "20050101-1233", 25_000, 5_000);
        lagg_till(&db, "Ung Två", "20050202-1231", 25_000, 5_000);
        // 1 äldre (född 1955) med 30 000 kr -> 10,21 % = 3 063 kr
        lagg_till(&db, "Äldre", "19550101-1232", 30_000, 8_000);
        // 1 ordinarie (född 1985) med 40 000 kr -> 31,42 % = 12 568 kr
        lagg_till(&db, "Ordinarie", "19850101-1236", 40_000, 11_000);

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
        db.markera_granskad(1, k.korning.id).unwrap();
        db.markera_bokford(1, k.korning.id, Some(1), Some("A1"))
            .unwrap();

        let agi = db.berakna_agi_manad(1, 2026, 5).unwrap();
        assert!(agi.har_loner);
        assert_eq!(agi.individuppgifter.len(), 4);
        assert_eq!(agi.ruta_497_kr, 29_000);
        // 10 405 (ung) + 3 063 (äldre) + 12 568 (ordinarie) = 26 036 kr
        assert_eq!(agi.ruta_487_kr, 26_036);
        // Bokfört: 10 404 + 3 063 + 12 568 = 26 035 kr -> diff +1 kr
        assert_eq!(agi.bokford_avgift_kr, 26_035);
        assert_eq!(agi.avrundningsdiff_avgift_kr, 1);
        assert_eq!(agi.summa_att_betala_kr, 26_036 + 29_000);
    }

    #[test]
    fn rattad_manad_och_manad_utan_loner() {
        let db = Db::i_minnet().unwrap();
        lagg_till(&db, "Anna", "19850101-1236", 40_000, 11_000);

        // Månad utan löner (januari 2026) -> noll-AGI med sista dag
        let tom = db.berakna_agi_manad(1, 2026, 1).unwrap();
        assert!(!tom.har_loner);
        assert!(tom.individuppgifter.is_empty());
        assert_eq!(tom.ruta_487_kr, 0);
        assert_eq!(tom.ruta_497_kr, 0);
        assert_eq!(tom.sista_dag, "2026-02-12");

        // Februari: bokförs felaktigt med 40 000 kr och rättas sedan
        let fel = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 2,
                    utbetalningsdag: None,
                },
            )
            .unwrap();
        db.markera_granskad(1, fel.korning.id).unwrap();
        db.markera_bokford(1, fel.korning.id, Some(1), Some("A1"))
            .unwrap();
        db.markera_rattad(1, fel.korning.id).unwrap();

        // Efter rättelse men före ny körning -> inga aktiva löner för februari
        let efter_rattelse = db.berakna_agi_manad(1, 2026, 2).unwrap();
        assert!(!efter_rattelse.har_loner);
        assert_eq!(efter_rattelse.ruta_487_kr, 0);

        // Ny körning för februari med 50 000 kr / 15 000 kr skatt -> AGI visar bara den nya
        let ratt = db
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
            ratt.korning.id,
            ratt.rader[0].id,
            &UppdateraRadInmatning {
                brutto_kr: 50_000,
                skatt_kr: 15_000,
            },
        )
        .unwrap();
        db.markera_granskad(1, ratt.korning.id).unwrap();
        db.markera_bokford(1, ratt.korning.id, Some(2), Some("A2"))
            .unwrap();

        let agi_feb = db.berakna_agi_manad(1, 2026, 2).unwrap();
        assert!(agi_feb.har_loner);
        assert_eq!(agi_feb.individuppgifter[0].ruta_011_kr, 50_000);
        assert_eq!(agi_feb.individuppgifter[0].ruta_001_kr, 15_000);
        assert_eq!(agi_feb.ruta_497_kr, 15_000);
        assert_eq!(agi_feb.ruta_487_kr, 15_710);
    }
}
