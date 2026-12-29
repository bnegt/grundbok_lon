//! Förmåner (bil, kost, friskvård, övriga skattepliktiga) enligt Inkomstskattelagen och Skatteverket:
//! - Bilförmån (`bil`): skatte- och avgiftspliktig, AGI ruta 013.
//! - Kostförmån (`kost`): skatte- och avgiftspliktig, AGI ruta 012 + kryss ruta 042.
//! - Övrig skattepliktig förmån (`ovrig_skattepliktig`): skatte- och avgiftspliktig, AGI ruta 012.
//! - Friskvårdsbidrag (`friskvard`): skattefritt upp till 5 000 kr per anställd och kalenderår
//!   (11 kap. 11–12 §§ IL). Överskrids 5 000 kr/år blir hela bidraget skatte- och avgiftspliktigt (ruta 012).
//!
//! Skattepliktiga förmåner ingår i underlaget för arbetsgivaravgifter (tillsammans med bruttolönen)
//! men betalas inte ut som kontant nettolön.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::anstalld::AnstalldFel;
use crate::avgift::berakna_arbetsgivaravgift;
use crate::db::Db;
use crate::lonekorning::{KorningStatus, LonekorningMedRader};

/// Skattefri årsgräns för friskvårdsbidrag per anställd och kalenderår (5 000 kr = 500 000 öre).
pub const FRISKVARD_GRANS_AR_ORE: i64 = 500_000;

/// Typ av förmån.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormanTyp {
    Bil,
    Kost,
    Friskvard,
    OvrigSkattepliktig,
}

impl FormanTyp {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Bil => "bil",
            Self::Kost => "kost",
            Self::Friskvard => "friskvard",
            Self::OvrigSkattepliktig => "ovrig_skattepliktig",
        }
    }

    pub fn parsa(s: &str) -> Result<Self, AnstalldFel> {
        match s {
            "bil" => Ok(Self::Bil),
            "kost" => Ok(Self::Kost),
            "friskvard" => Ok(Self::Friskvard),
            "ovrig_skattepliktig" => Ok(Self::OvrigSkattepliktig),
            _ => Err(AnstalldFel::Validering(format!("Okänd förmånstyp: {s}"))),
        }
    }
}

/// Indata för en enskild förmånspost på en lönekörningsrad.
#[derive(Debug, Clone, Deserialize)]
pub struct FormanInmatning {
    pub typ: FormanTyp,
    pub beskrivning: String,
    /// Förmånsvärde i hela kronor.
    pub belopp_kr: i64,
}

/// Indata för att spara alla förmåner på en rad i ett lönekörningsutkast.
#[derive(Debug, Clone, Deserialize)]
pub struct FormanerRadInmatning {
    pub poster: Vec<FormanInmatning>,
}

/// Sparad och klassificerad förmånspost.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormanPost {
    pub typ: FormanTyp,
    pub beskrivning: String,
    pub belopp_ore: i64,
    pub skattepliktig: bool,
    /// AGI-ruta: `"013"` (bil), `"012"` (kost/övrig/skattepliktig friskvård) eller `""` (skattefri).
    pub agi_ruta: String,
}

/// Klassificerar en förmån enligt Skatteverkets regler (skattepliktig eller skattefri samt AGI-ruta).
pub fn klassificera_forman(
    typ: FormanTyp,
    belopp_ore: i64,
    tidigare_friskvard_ar_ore: i64,
) -> (bool, &'static str) {
    match typ {
        FormanTyp::Bil => (true, "013"),
        FormanTyp::Kost | FormanTyp::OvrigSkattepliktig => (true, "012"),
        FormanTyp::Friskvard => {
            if tidigare_friskvard_ar_ore + belopp_ore <= FRISKVARD_GRANS_AR_ORE {
                (false, "")
            } else {
                (true, "012")
            }
        }
    }
}

impl Db {
    /// Registrerar förmåner på en rad i ett lönekörningsutkast och räknar om arbetsgivaravgiften
    /// på det samlade avgiftsunderlaget (`brutto_ore + skattepliktig_forman_ore`).
    pub fn registrera_formaner(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
        inmatning: &FormanerRadInmatning,
    ) -> Result<LonekorningMedRader, AnstalldFel> {
        let korning = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .ok_or(AnstalldFel::HittadesInte)?;
        if korning.korning.status != KorningStatus::Utkast {
            return Err(AnstalldFel::Konflikt(
                "Förmåner kan bara ändras så länge lönekörningen är ett utkast".into(),
            ));
        }
        let rad = korning
            .rader
            .iter()
            .find(|r| r.id == rad_id)
            .ok_or(AnstalldFel::HittadesInte)?;

        // Hämta tidigare bokförd friskvård under samma kalenderår för denna anställd.
        let tidigare_friskvard: i64 = self.med_anslutning(|conn| {
            conn.query_row(
                "SELECT COALESCE(SUM(f.belopp_ore), 0)
                 FROM lonekorning_formaner f
                 JOIN lonekorning_rader r ON r.id = f.korning_rad_id
                 JOIN lonekorningar k ON k.id = r.korning_id
                 WHERE k.foretag_id = ?1
                   AND r.anstalld_id = ?2
                   AND k.ar = ?3
                   AND k.status = 'bokford'
                   AND k.rattad = 0
                   AND f.typ = 'friskvard'
                   AND r.id != ?4",
                params![foretag_id, rad.anstalld_id, korning.korning.ar, rad_id],
                |row| row.get(0),
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))
        })?;

        let mut sparade = Vec::with_capacity(inmatning.poster.len());
        let mut ack_frisk = tidigare_friskvard;
        let mut bil_ore = 0_i64;
        let mut ovrig_ore = 0_i64;
        let mut har_kost = false;

        for p in &inmatning.poster {
            let beskrivning = p.beskrivning.trim().to_string();
            if beskrivning.is_empty() {
                return Err(AnstalldFel::Validering(
                    "Beskrivning av förmån måste anges".into(),
                ));
            }
            if p.belopp_kr < 0 {
                return Err(AnstalldFel::Validering(
                    "Förmånsvärde kan inte vara negativt".into(),
                ));
            }
            let belopp_ore = p
                .belopp_kr
                .checked_mul(100)
                .ok_or_else(|| AnstalldFel::Validering("Ogiltigt förmånsvärde".into()))?;
            let (skattepliktig, agi_ruta) = klassificera_forman(p.typ, belopp_ore, ack_frisk);
            if p.typ == FormanTyp::Friskvard {
                ack_frisk += belopp_ore;
            }
            if skattepliktig {
                match agi_ruta {
                    "013" => bil_ore += belopp_ore,
                    "012" => ovrig_ore += belopp_ore,
                    _ => {}
                }
                if p.typ == FormanTyp::Kost && belopp_ore > 0 {
                    har_kost = true;
                }
            }
            sparade.push(FormanPost {
                typ: p.typ,
                beskrivning,
                belopp_ore,
                skattepliktig,
                agi_ruta: agi_ruta.to_string(),
            });
        }

        let skattepliktig_forman_ore = bil_ore + ovrig_ore;
        let avgiftsunderlag_ore = rad.brutto_ore + skattepliktig_forman_ore;
        let avgift = berakna_arbetsgivaravgift(
            korning.korning.ar,
            korning.korning.manad,
            rad.fodelsear,
            avgiftsunderlag_ore,
        )
        .map_err(AnstalldFel::Validering)?;

        self.med_anslutning_mut(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            tx.execute(
                "DELETE FROM lonekorning_formaner WHERE korning_rad_id = ?1",
                params![rad_id],
            )
            .map_err(|e| AnstalldFel::Databas(e.to_string()))?;

            for s in &sparade {
                tx.execute(
                    "INSERT INTO lonekorning_formaner
                        (korning_rad_id, typ, beskrivning, belopp_ore, skattepliktig, agi_ruta)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        rad_id,
                        s.typ.as_str(),
                        s.beskrivning,
                        s.belopp_ore,
                        i64::from(s.skattepliktig),
                        s.agi_ruta,
                    ],
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            }

            tx.execute(
                "UPDATE lonekorning_rader
                 SET skattepliktig_forman_ore = ?1,
                     bilforman_ore = ?2,
                     ovrig_forman_ore = ?3,
                     har_kostforman = ?4,
                     arbetsgivaravgift_ore = ?5,
                     avgift_text = ?6
                 WHERE id = ?7 AND korning_id = ?8",
                params![
                    skattepliktig_forman_ore,
                    bil_ore,
                    ovrig_ore,
                    i64::from(har_kost),
                    avgift.avgift_ore,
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

    /// Hämtar registrerade förmånsposter för en rad i en lönekörning.
    pub fn hamta_formaner(
        &self,
        foretag_id: i64,
        korning_id: i64,
        rad_id: i64,
    ) -> Result<Vec<FormanPost>, AnstalldFel> {
        let _ = self
            .hamta_lonekorning(foretag_id, korning_id)?
            .and_then(|k| k.rader.into_iter().find(|r| r.id == rad_id))
            .ok_or(AnstalldFel::HittadesInte)?;

        self.med_anslutning(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT typ, beskrivning, belopp_ore, skattepliktig, agi_ruta
                     FROM lonekorning_formaner
                     WHERE korning_rad_id = ?1
                     ORDER BY id ASC",
                )
                .map_err(|e| AnstalldFel::Databas(e.to_string()))?;
            let rader = stmt
                .query_map(params![rad_id], |r| {
                    let typ_s: String = r.get(0)?;
                    let typ = FormanTyp::parsa(&typ_s).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(e),
                        )
                    })?;
                    let skatt_int: i64 = r.get(3)?;
                    Ok(FormanPost {
                        typ,
                        beskrivning: r.get(1)?,
                        belopp_ore: r.get(2)?,
                        skattepliktig: skatt_int != 0,
                        agi_ruta: r.get(4)?,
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
    fn friskvard_upp_till_5000_skattefri_och_over_blir_skattepliktig() {
        assert_eq!(klassificera_forman(FormanTyp::Friskvard, 500_000, 0), (false, ""));
        assert_eq!(klassificera_forman(FormanTyp::Friskvard, 100_000, 450_000), (true, "012"));
        assert_eq!(klassificera_forman(FormanTyp::Bil, 450_000, 0), (true, "013"));
        assert_eq!(klassificera_forman(FormanTyp::Kost, 120_000, 0), (true, "012"));
    }

    #[test]
    fn bil_kost_och_friskvard_paverkar_avgift_och_agi_rutor() {
        let db = Db::i_minnet().unwrap();
        db.skapa_anstalld(
            1,
            &AnstalldInmatning {
                namn: "Förmån Test".into(),
                personnummer: "19850101-1236".into(),
                manadslon_kr: 40_000,
                skatteavdrag_kr: 13_000,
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

        // Bilförmån 5 000 kr (ruta 013), kostförmån 1 000 kr (ruta 012 + 042), skattefri friskvård 3 000 kr
        let uppd = db
            .registrera_formaner(
                1,
                k.korning.id,
                rad_id,
                &FormanerRadInmatning {
                    poster: vec![
                        FormanInmatning {
                            typ: FormanTyp::Bil,
                            beskrivning: "Tjänstebil".into(),
                            belopp_kr: 5_000,
                        },
                        FormanInmatning {
                            typ: FormanTyp::Kost,
                            beskrivning: "Fri lunch".into(),
                            belopp_kr: 1_000,
                        },
                        FormanInmatning {
                            typ: FormanTyp::Friskvard,
                            beskrivning: "Gymkort".into(),
                            belopp_kr: 3_000,
                        },
                    ],
                },
            )
            .unwrap();

        let r = &uppd.rader[0];
        assert_eq!(r.brutto_ore, 4_000_000); // Kontant bruttolön oförändrad
        assert_eq!(r.netto_ore, 2_700_000); // Kontant nettolön = 40 000 - 13 000
        assert_eq!(r.bilforman_ore, 500_000);
        assert_eq!(r.ovrig_forman_ore, 100_000);
        assert_eq!(r.skattepliktig_forman_ore, 600_000);
        assert!(r.har_kostforman);
        // Avgiftsunderlag = 40 000 + 6 000 = 46 000 kr -> 31,42 % = 14 453,20 -> 14 453 kr
        assert_eq!(r.arbetsgivaravgift_ore, 1_445_300);

        // Bokför och kontrollera AGI-rutorna 011, 012, 013, 042 och 487
        db.markera_granskad(1, k.korning.id).unwrap();
        db.markera_bokford(1, k.korning.id, Some(1), Some("A1"))
            .unwrap();
        let agi = db.berakna_agi_manad(1, 2026, 5).unwrap();
        assert_eq!(agi.individuppgifter[0].ruta_011_kr, 40_000);
        assert_eq!(agi.individuppgifter[0].ruta_012_kr, 1_000);
        assert_eq!(agi.individuppgifter[0].ruta_013_kr, 5_000);
        assert!(agi.individuppgifter[0].ruta_042_kost);
        assert_eq!(agi.ruta_487_kr, 14_453);
    }
}
