//! Validering av svenska personnummer och samordningsnummer.
//!
//! Personnummer skrivs aldrig ut i `Debug`-format eller felmeddelanden för att
//! förhindra att de råkar hamna i loggar.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Ett validerat svenskt personnummer eller samordningsnummer på formen `ÅÅÅÅMMDD-NNNN`.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Personnummer(String);

impl fmt::Debug for Personnummer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Personnummer(\"[maskerat]\")")
    }
}

/// Fel vid tolkning eller validering av personnummer.
/// Innehåller aldrig själva personnumret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonnummerFel(&'static str);

impl fmt::Display for PersonnummerFel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for PersonnummerFel {}

impl Personnummer {
    /// Tolkar och validerar ett 10- eller 12-siffrigt svenskt personnummer eller samordningsnummer.
    ///
    /// Tillåtna format: `ÅÅÅÅMMDD-NNNN`, `ÅÅÅÅMMDDNNNN`, `ÅÅMMDD-NNNN`, `ÅÅMMDD+NNNN`, `ÅÅMMDDNNNN`.
    /// Normaliserar till `ÅÅÅÅMMDD-NNNN`.
    pub fn parsa(inmatning: &str) -> Result<Self, PersonnummerFel> {
        Self::parsa_med_ar(inmatning, aktuellt_ar())
    }

    /// Som `parsa`, men med explicit referensår (användbart för deterministiska tester av 10-siffriga nummer).
    pub fn parsa_med_ar(inmatning: &str, referens_ar: i32) -> Result<Self, PersonnummerFel> {
        let ren = inmatning.trim();
        let mut siffror = String::with_capacity(12);
        let mut har_plus = false;

        for c in ren.chars() {
            if c.is_ascii_digit() {
                siffror.push(c);
            } else if c == '-' || c == ' ' {
                // Tillåtna skiljetecken
            } else if c == '+' {
                har_plus = true;
            } else {
                return Err(PersonnummerFel(
                    "Personnummer får bara innehålla siffror, bindestreck eller plus",
                ));
            }
        }

        let (ar, tio_siffror) = match siffror.len() {
            12 => {
                let ar: i32 = siffror[0..4]
                    .parse()
                    .map_err(|_| PersonnummerFel("Ogiltigt årtal i personnummer"))?;
                (ar, &siffror[2..12])
            }
            10 => {
                let yy: i32 = siffror[0..2]
                    .parse()
                    .map_err(|_| PersonnummerFel("Ogiltigt årtal i personnummer"))?;
                let sekel = (referens_ar / 100) * 100;
                let mut ar = sekel + yy;
                if ar > referens_ar {
                    ar -= 100;
                }
                if har_plus {
                    ar -= 100;
                }
                (ar, siffror.as_str())
            }
            _ => {
                return Err(PersonnummerFel(
                    "Personnummer måste bestå av 10 eller 12 siffror",
                ));
            }
        };

        let manad: u32 = tio_siffror[2..4]
            .parse()
            .map_err(|_| PersonnummerFel("Ogiltig månad i personnummer"))?;
        let ra_dag: u32 = tio_siffror[4..6]
            .parse()
            .map_err(|_| PersonnummerFel("Ogiltig dag i personnummer"))?;

        // Samordningsnummer har dag 61–91 (verklig dag + 60).
        let dag = if (61..=91).contains(&ra_dag) {
            ra_dag - 60
        } else {
            ra_dag
        };

        if !giltigt_datum(ar, manad, dag) {
            return Err(PersonnummerFel("Ogiltigt datum i personnummer"));
        }

        if !luhn_giltig(tio_siffror) {
            return Err(PersonnummerFel("Felaktig kontrollsiffra i personnummer"));
        }

        let normaliserat = format!(
            "{ar:04}{manad:02}{ra_dag:02}-{}",
            &tio_siffror[6..10]
        );
        Ok(Self(normaliserat))
    }

    /// Returnerar det normaliserade numret (`ÅÅÅÅMMDD-NNNN`).
    /// Skriv aldrig detta värde till loggar.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Födelseår (`ÅÅÅÅ`), t.ex. för beräkning av arbetsgivaravgift.
    pub fn fodelsear(&self) -> i32 {
        self.0[0..4].parse().unwrap_or(0)
    }

    /// Returnerar `true` om numret är ett samordningsnummer (dag 61–91).
    pub fn ar_samordningsnummer(&self) -> bool {
        self.0[6..8]
            .parse::<u32>()
            .is_ok_and(|d| (61..=91).contains(&d))
    }
}

fn ar_skottar(ar: i32) -> bool {
    (ar % 4 == 0 && ar % 100 != 0) || (ar % 400 == 0)
}

fn giltigt_datum(ar: i32, manad: u32, dag: u32) -> bool {
    if !(1850..=2100).contains(&ar) || !(1..=12).contains(&manad) || dag == 0 {
        return false;
    }
    let max_dag = match manad {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if ar_skottar(ar) {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    dag <= max_dag
}

/// Kontrollerar Luhn-kontrollsiffran för 10-siffriga `ÅÅMMDDNNNC`.
fn luhn_giltig(tio_siffror: &str) -> bool {
    let bytes = tio_siffror.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    let mut summa: u32 = 0;
    for (i, &b) in bytes[0..9].iter().enumerate() {
        let siffra = (b - b'0') as u32;
        let produkt = if i % 2 == 0 { siffra * 2 } else { siffra };
        summa += if produkt >= 10 { produkt - 9 } else { produkt };
    }
    let forvantad = (10 - (summa % 10)) % 10;
    let faktisk = (bytes[9] - b'0') as u32;
    forvantad == faktisk
}

/// Beräknar nuvarande kalenderår i UTC utan externa datum-beroenden.
fn aktuellt_ar() -> i32 {
    let sek = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let dagar = sek.div_euclid(86_400);
    // Howard Hinnants civil_from_days-algoritm
    let z = dagar + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn godkanner_giltigt_personnummer_och_normaliserar() {
        let p = Personnummer::parsa_med_ar("19850101-1236", 2026).unwrap();
        assert_eq!(p.as_str(), "19850101-1236");
        assert_eq!(p.fodelsear(), 1985);
        assert!(!p.ar_samordningsnummer());

        // 10-siffrigt och utan bindestreck
        let p10 = Personnummer::parsa_med_ar("8501011236", 2026).unwrap();
        assert_eq!(p10.as_str(), "19850101-1236");

        // Skottdag 2000-02-29
        let skott = Personnummer::parsa_med_ar("20000229-1235", 2026).unwrap();
        assert_eq!(skott.fodelsear(), 2000);
    }

    #[test]
    fn godkanner_giltigt_samordningsnummer() {
        let s = Personnummer::parsa_med_ar("19900375-1238", 2026).unwrap();
        assert_eq!(s.as_str(), "19900375-1238");
        assert_eq!(s.fodelsear(), 1990);
        assert!(s.ar_samordningsnummer());
    }

    #[test]
    fn nekar_felaktig_kontrollsiffra_och_ogiltigt_datum() {
        // Fel kontrollsiffra (7 i stället för 6)
        assert!(Personnummer::parsa_med_ar("19850101-1237", 2026).is_err());
        // Ogiltig månad
        assert!(Personnummer::parsa_med_ar("19851301-1230", 2026).is_err());
        // 1999 var inget skottår
        assert!(Personnummer::parsa_med_ar("19990229-1230", 2026).is_err());
        // Samordningsnummer med ogiltig dag (92 -> dag 32)
        assert!(Personnummer::parsa_med_ar("19900392-1230", 2026).is_err());
        // För kort
        assert!(Personnummer::parsa_med_ar("19850101", 2026).is_err());
    }

    #[test]
    fn debug_och_felmeddelanden_lacker_aldrig_personnummer() {
        let p = Personnummer::parsa_med_ar("19850101-1236", 2026).unwrap();
        let dbg = format!("{p:?}");
        assert!(!dbg.contains("19850101"));
        assert!(!dbg.contains("1236"));

        let err = Personnummer::parsa_med_ar("19850101-1237", 2026).unwrap_err();
        let msg = err.to_string();
        assert!(!msg.contains("19850101"));
        assert!(!msg.contains("1237"));
    }
}
