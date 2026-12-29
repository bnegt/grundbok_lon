//! Sjuklön och karensavdrag enligt Lag (1991:1047) om sjuklön (SjLL):
//! - Sjuklöneperioden är dag 1–14 (från dag 15 betalar Försäkringskassan sjukpenning).
//! - Sjuklön utgör 80 % av det lönebortfall den anställde gör under sjuklöneperioden (6 § SjLL).
//! - Karensavdraget utgör 20 % av en genomsnittlig veckas sjuklön (= 16 % av veckolönen)
//!   och får aldrig överstiga den sjuklön som faktiskt betalas ut (6 § SjLL).
//! - Vid återinsjuknande inom 5 kalenderdagar görs inget nytt karensavdrag (7 § SjLL).

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::anstalld::AnstalldFel;
use crate::avgift::berakna_arbetsgivaravgift;
use crate::db::Db;
use crate::lonekorning::{KorningStatus, LonekorningMedRader};

/// Standard veckoarbetstid (heltid 40 timmar/vecka).
pub const STANDARD_VECKOARBETSTID: i64 = 40;
/// Sista dagen i arbetsgivarens sjuklöneperiod (dag 1–14).
pub const SJUKLONEPERIOD_MAX_DAG: i32 = 14;

/// Indata för en enskild sjukfrånvarodag.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct SjukdagInmatning {
    /// Datum (ÅÅÅÅ-MM-DD).
    pub datum: String,
    /// Frånvarotimmar i hundradelar (t.ex. 800 = 8,00 timmar, 450 = 4,50 timmar).
    pub timmar_hundradelar: i64,
    /// Vilken dag i sjukperioden det är (1–14 ger sjuklön, ≥ 15 ger bara löneavdrag).
    pub dag_i_sjukperiod: i32,
}

/// Indata för att registrera sjukfrånvaro på en rad i ett lönekörningsutkast.
#[derive(Debug, Clone, Deserialize)]
pub struct SjukfranvaroInmatning {
    pub dagar: Vec<SjukdagInmatning>,
    /// Normal veckoarbetstid i hela timmar (standard 40).
    #[serde(default)]
    pub veckoarbetstid_timmar: Option<i64>,
    /// Sant vid återinsjuknande inom 5 kalenderdagar (inget nytt karensavdrag).
    #[serde(default)]
    pub aterinsjuknande: bool,
}

/// Beräknat underlag per sjukdag.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SjukdagUnderlag {
    pub datum: String,
    pub timmar_hundradelar: i64,
    pub dag_i_sjukperiod: i32,
    pub sjukavdrag_ore: i64,
    pub sjuklon_ore: i64,
}

/// Samlad beräkning för sjukfrånvaro på en lönekörningsrad.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SjuklonBerakning {
    pub dagar: Vec<SjukdagUnderlag>,
    pub summa_sjukavdrag_ore: i64,
    pub summa_sjuklon_ore: i64,
    pub karensavdrag_ore: i64,
    /// Utbetald sjuklön efter karensavdrag (`summa_sjuklon_ore - karensavdrag_ore`).
    pub sjuklon_efter_karens_ore: i64,
    /// Nettoeffekt på bruttolönen (`-summa_sjukavdrag_ore + sjuklon_efter_karens_ore`).
    pub netto_bruttojustering_ore: i64,
}

/// Beräknar sjukavdrag, sjuklön (80 %) och karensavdrag (20 % av genomsnittlig veckas sjuklön)
/// i ören med underlag per dag.
pub fn berakna_sjuklon(
    manadslon_ore: i64,
    veckoarbetstid_timmar: i64,
    dagar: &[SjukdagInmatning],
    aterinsjuknande: bool,
) -> Result<SjuklonBerakning, AnstalldFel> {
    if manadslon_ore < 0 {
        return Err(AnstalldFel::Validering(
            "Månadslön kan inte vara negativ".into(),
        ));
    }
    if veckoarbetstid_timmar <= 0 || veckoarbetstid_timmar > 60 {
        return Err(AnstalldFel::Validering(
            "Veckoarbetstid måste vara mellan 1 och 60 timmar".into(),
        ));
    }

    let veckolon_ore = (manadslon_ore * 12) / 52;
    let mut underlag = Vec::with_capacity(dagar.len());
    let mut summa_avdrag = 0_i64;
    let mut summa_sjuklon = 0_i64;

    for d in dagar {
        if d.datum.trim().len() != 10 {
            return Err(AnstalldFel::Validering(
                "Datum för sjukdag måste anges som ÅÅÅÅ-MM-DD".into(),
            ));
        }
        if d.timmar_hundradelar <= 0 || d.timmar_hundradelar > 2400 {
            return Err(AnstalldFel::Validering(
                "Frånvarotimmar per dag måste vara större än 0 och högst 24 timmar".into(),
            ));
        }
        if d.dag_i_sjukperiod < 1 {
            return Err(AnstalldFel::Validering(
                "Dag i sjukperiod måste vara minst 1".into(),
            ));
        }

        let avdrag_ore = (veckolon_ore * d.timmar_hundradelar) / (veckoarbetstid_timmar * 100);
        let sjuklon_ore = if d.dag_i_sjukperiod <= SJUKLONEPERIOD_MAX_DAG {
            (avdrag_ore * 80) / 100
        } else {
            0
        };

        summa_avdrag += avdrag_ore;
        summa_sjuklon += sjuklon_ore;
        underlag.push(SjukdagUnderlag {
            datum: d.datum.trim().to_string(),
            timmar_hundradelar: d.timmar_hundradelar,
            dag_i_sjukperiod: d.dag_i_sjukperiod,
            sjukavdrag_ore: avdrag_ore,
            sjuklon_ore,
        });
    }

    // 20 % av genomsnittlig veckas sjuklön = 20 % * 80 % * veckolön = 16 % av veckolönen.
    let fullt_karens_ore = if aterinsjuknande || summa_sjuklon == 0 {
        0
    } else {
        (veckolon_ore * 16) / 100
    };
    // Karensavdraget får aldrig överstiga den faktiska sjuklönen (6 § 2 st. SjLL).
    let karensavdrag_ore = fullt_karens_ore.min(summa_sjuklon);
    let sjuklon_efter_karens_ore = summa_sjuklon - karensavdrag_ore;
    let netto_bruttojustering_ore = -summa_avdrag + sjuklon_efter_karens_ore;

    Ok(SjuklonBerakning {
        dagar: underlag,
        summa_sjukavdrag_ore: summa_avdrag,
        summa_sjuklon_ore: summa_sjuklon,
        karensavdrag_ore,
        sjuklon_efter_karens_ore,
        netto_bruttojustering_ore,
    })
}

impl Db {
    /// Registrerar sjukfrånvaro (per dag) på en rad i ett lönekörningsutkast och räknar om raden.
    pub fn registrera_sjukfranvaro(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
        inmatning: &SjukfranvaroInmatning,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Utkast {
            return Err(AnstalldFel::Konflikt(
                "Sjuklön kan bara ändras så länge lönekörningen är ett utkast".into(),
            ));
        }
        let rad = korning
            .rader
            .iter()
            .find(|r| r.id == rad_id)
            .ok_or(AnstalldFel::HittadesInte)?;

        let veckoarbetstid = inmatning
            .veckoarbetstid_timmar
            .unwrap_or(STANDARD_VECKOARBETSTID);
        let berakning = berakna_sjuklon(
            rad.grund_brutto_ore,
            veckoarbetstid,
            &inmatning.dagar,
            inmatning.aterinsjuknande,
        )?;

        let ny_brutto_ore = (rad.grund_brutto_ore
            + rad.semestertillagg_ore
            + rad.semesterersattning_ore
            + berakning.netto_bruttojustering_ore)
            .max(0);
        let ny_skatt_ore = rad.skatt_ore.min(ny_brutto_ore);
        let avgift = berakna_arbetsgivaravgift(
            korning.korning.ar,
            korning.korning.manad,
            rad.fodelsear,
            ny_brutto_ore,
        )
        .map_err(AnstalldFel::Validering)?;
        let netto_ore = ny_brutto_ore - ny_skatt_ore;

        self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            tx.execute(
                "DELETE FROM sjukfranvaro_dagar WHERE korning_rad_id = ?1",
                params![rad_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))?;

            for d in &berakning.dagar {
                tx.execute(
                    "INSERT INTO sjukfranvaro_dagar
                        (korning_rad_id, datum, timmar_hundradelar, dag_i_sjukperiod,
                         sjukavdrag_ore, sjuklon_ore)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        rad_id,
                        d.datum,
                        d.timmar_hundradelar,
                        d.dag_i_sjukperiod,
                        d.sjukavdrag_ore,
                        d.sjuklon_ore,
                    ],
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            }

            tx.execute(
                "UPDATE lonekorning_rader
                 SET sjukavdrag_ore = ?1,
                     sjuklon_ore = ?2,
                     karensavdrag_ore = ?3,
                     brutto_ore = ?4,
                     skatt_ore = ?5,
                     arbetsgivaravgift_ore = ?6,
                     netto_ore = ?7,
                     avgift_text = ?8
                 WHERE id = ?9 AND korning_id = ?10",
                params![
                    berakning.summa_sjukavdrag_ore,
                    berakning.summa_sjuklon_ore,
                    berakning.karensavdrag_ore,
                    ny_brutto_ore,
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

    /// Hämtar sparat dagsunderlag för sjukfrånvaro på en rad i en lönekörning.
    pub fn hamta_sjukfranvaro_dagar(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
    ) -> Result<Vec<SjukdagUnderlag>, AnstalldFel> {
        let _ = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .and_then(|k| k.rader.into_iter().find(|r| r.id == rad_id))
            .ok_or(AnstalldFel::HittadesInte)?;

        self.med_anslutning(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT datum, timmar_hundradelar, dag_i_sjukperiod, sjukavdrag_ore, sjuklon_ore
                     FROM sjukfranvaro_dagar
                     WHERE korning_rad_id = ?1
                     ORDER BY datum ASC",
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let rader = stmt
                .query_map(params![rad_id], |r| {
                    Ok(SjukdagUnderlag {
                        datum: r.get(0)?,
                        timmar_hundradelar: r.get(1)?,
                        dag_i_sjukperiod: r.get(2)?,
                        sjukavdrag_ore: r.get(3)?,
                        sjuklon_ore: r.get(4)?,
                    })
                })
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let mut ut = Vec::new();
            for r in rader {
                ut.push(r.map_err(|e| AnstalldFel::Databas(e.to_string()))?);
            }
            Ok(ut)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;
    use crate::lonekorning::NyLonekorning;

    #[test]
    fn sjuklon_karensavdrag_och_tak_vid_kort_franvaro() {
        // Månadslön 52 000 kr -> veckolön exakt 12 000 kr -> timlön 300 kr (vid 40h/v)
        // 1 heldag (8h): avdrag 2 400 kr, sjuklön (80 %) 1 920 kr.
        // Karensavdrag: 20 % av (80 % av 12 000) = 1 920 kr -> sjuklön efter karens = 0 kr!
        let en_dag = berakna_sjuklon(
            5_200_000,
            40,
            &[SjukdagInmatning {
                datum: "2026-05-04".into(),
                timmar_hundradelar: 800,
                dag_i_sjukperiod: 1,
            }],
            false,
        )
        .unwrap();
        assert_eq!(en_dag.summa_sjukavdrag_ore, 240_000);
        assert_eq!(en_dag.summa_sjuklon_ore, 192_000);
        assert_eq!(en_dag.karensavdrag_ore, 192_000);
        assert_eq!(en_dag.sjuklon_efter_karens_ore, 0);

        // Halvdag (4h): sjuklön 960 kr -> karensavdraget begränsas till 960 kr (aldrig > sjuklön!)
        let halvdag = berakna_sjuklon(
            5_200_000,
            40,
            &[SjukdagInmatning {
                datum: "2026-05-04".into(),
                timmar_hundradelar: 400,
                dag_i_sjukperiod: 1,
            }],
            false,
        )
        .unwrap();
        assert_eq!(halvdag.summa_sjuklon_ore, 96_000);
        assert_eq!(halvdag.karensavdrag_ore, 96_000);
        assert_eq!(halvdag.sjuklon_efter_karens_ore, 0);

        // 3 dagar (dag 1, 2, 15): dag 15 ger avdrag men 0 kr sjuklön (Försäkringskassan tar över)
        let tre = berakna_sjuklon(
            5_200_000,
            40,
            &[
                SjukdagInmatning {
                    datum: "2026-05-04".into(),
                    timmar_hundradelar: 800,
                    dag_i_sjukperiod: 1,
                },
                SjukdagInmatning {
                    datum: "2026-05-05".into(),
                    timmar_hundradelar: 800,
                    dag_i_sjukperiod: 2,
                },
                SjukdagInmatning {
                    datum: "2026-05-18".into(),
                    timmar_hundradelar: 800,
                    dag_i_sjukperiod: 15,
                },
            ],
            false,
        )
        .unwrap();
        assert_eq!(tre.dagar[2].sjuklon_ore, 0);
        assert_eq!(tre.summa_sjukavdrag_ore, 720_000);
        assert_eq!(tre.summa_sjuklon_ore, 384_000);
        assert_eq!(tre.karensavdrag_ore, 192_000);
        assert_eq!(tre.sjuklon_efter_karens_ore, 192_000);
    }

    #[test]
    fn aterinsjuknande_ger_inget_karensavdrag_och_sparas_per_dag() {
        let db = Db::i_minnet().unwrap();
        db.skapa_anstalld(
            1,
            &AnstalldInmatning {
                namn: "Sjuk Test".into(),
                personnummer: "19850101-1236".into(),
                manadslon_kr: 52_000,
                skatteavdrag_kr: 15_000,
                lonekonto: 7210,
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
        let rad_id = k.rader[0].id;

        let uppd = db
            .registrera_sjukfranvaro(
                1,
                k.korning.id,
                rad_id,
                &SjukfranvaroInmatning {
                    dagar: vec![SjukdagInmatning {
                        datum: "2026-05-10".into(),
                        timmar_hundradelar: 800,
                        dag_i_sjukperiod: 4,
                    }],
                    veckoarbetstid_timmar: Some(40),
                    aterinsjuknande: true,
                },
            )
            .unwrap();

        assert_eq!(uppd.rader[0].karensavdrag_ore, 0);
        assert_eq!(uppd.rader[0].sjukavdrag_ore, 240_000);
        assert_eq!(uppd.rader[0].sjuklon_ore, 192_000);
        // 52 000 - 2 400 + 1 920 = 51 520 kr
        assert_eq!(uppd.rader[0].brutto_ore, 5_152_000);

        let dagar = db
            .hamta_sjukfranvaro_dagar(1, k.korning.id, rad_id)
            .unwrap();
        assert_eq!(dagar.len(), 1);
        assert_eq!(dagar[0].datum, "2026-05-10");
    }
}
