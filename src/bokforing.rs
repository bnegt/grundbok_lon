//! Bokföring av lönekörningar och skatteöverföring (1630) mot Grundboks HTTP-API.

use std::collections::BTreeMap;

use reqwest::StatusCode as ReqStatus;
use serde::{Deserialize, Serialize};

use crate::anstalld::AnstalldFel;
use crate::lonekorning::LonekorningMedRader;

pub const KONTO_BANK_STANDARD: u16 = 1930;
pub const KONTO_SKATTEKONTO: u16 = 1630;
pub const KONTO_PERSONALSKATT: u16 = 2710;
pub const KONTO_SOCIALA_KOSTNAD: u16 = 7510;
pub const KONTO_SOCIALA_SKULD: u16 = 2731;

/// En verifikationsrad i Grundboks `bokfor_verifikation`-kommando.
/// Positivt belopp = debet, negativt belopp = kredit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifikationRad {
    pub konto: u16,
    pub ore: i64,
}

/// Färdigbyggt verifikationsutkast redo för `dry_run` eller bokföring.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifikationUtkast {
    pub datum: String,
    pub text: String,
    pub motpart: String,
    pub rader: Vec<VerifikationRad>,
    /// Varning som ska visas vid granskning när körningen bara innehåller en anställd.
    pub en_anstalld_varning: Option<String>,
}

/// Resultat från `POST /api/v1/companies/{id}/commands` vid bokföring.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BokfordVerifikation {
    pub id: i64,
    pub nummer: String,
}

/// Fel vid kommunikation med Grundboks API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BokforingFel {
    Regel(String),
    Behorighet(String),
    Natverk(String),
}

impl std::fmt::Display for BokforingFel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Regel(m) | Self::Behorighet(m) | Self::Natverk(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for BokforingFel {}

/// Bygger en samlad löneverifikation utan namn på enskilda anställda.
///
/// Konton:
/// - Lönekonto (`7010`, `7210`, `7220`) debet (summerat per konto)
/// - `2710` (personalskatt) kredit
/// - `bankkonto` (standard `1930`) kredit (nettolön)
/// - `7510` (arbetsgivaravgifter) debet
/// - `2731` (avräkning lagstadgade sociala avgifter) kredit
pub fn bygg_loneverifikation(
    k: &LonekorningMedRader,
    bankkonto: u16,
) -> Result<VerifikationUtkast, AnstalldFel> {
    if k.rader.is_empty() {
        return Err(AnstalldFel::Validering(
            "Lönekörningen saknar rader att bokföra".into(),
        ));
    }

    let mut per_konto: BTreeMap<u16, i64> = BTreeMap::new();
    for rad in &k.rader {
        *per_konto.entry(rad.lonekonto as u16).or_insert(0) += rad.brutto_ore;
    }

    let mut rader = Vec::new();
    for (konto, ore) in per_konto {
        if ore > 0 {
            rader.push(VerifikationRad { konto, ore });
        }
    }
    if k.summa_skatt_ore > 0 {
        rader.push(VerifikationRad {
            konto: KONTO_PERSONALSKATT,
            ore: -k.summa_skatt_ore,
        });
    }
    if k.summa_netto_ore > 0 {
        rader.push(VerifikationRad {
            konto: bankkonto,
            ore: -k.summa_netto_ore,
        });
    }
    if k.summa_arbetsgivaravgift_ore > 0 {
        rader.push(VerifikationRad {
            konto: KONTO_SOCIALA_KOSTNAD,
            ore: k.summa_arbetsgivaravgift_ore,
        });
        rader.push(VerifikationRad {
            konto: KONTO_SOCIALA_SKULD,
            ore: -k.summa_arbetsgivaravgift_ore,
        });
    }

    let balans: i64 = rader.iter().map(|r| r.ore).sum();
    if balans != 0 {
        return Err(AnstalldFel::Validering(
            "Löneverifikationen balanserar inte".into(),
        ));
    }

    let en_anstalld_varning = if k.rader.len() == 1 {
        Some(
            "Körningen innehåller bara en anställd. Inga namn skrivs i verifikationen, men lönen går ändå att läsa ut ur bokföringen.".into(),
        )
    } else {
        None
    };

    Ok(VerifikationUtkast {
        datum: k.korning.utbetalningsdag.clone(),
        text: format!("Lön {:04}-{:02}", k.korning.ar, k.korning.manad),
        motpart: "Anställda".into(),
        rader,
        en_anstalld_varning,
    })
}

/// Bygger verifikation för överföring av personalskatt (`2710`) och arbetsgivaravgifter (`2731`)
/// till skattekontot (`1630`).
pub fn bygg_skatteoverforing(
    k: &LonekorningMedRader,
    datum: &str,
) -> Result<VerifikationUtkast, AnstalldFel> {
    let total = k.summa_skatt_ore + k.summa_arbetsgivaravgift_ore;
    if total <= 0 {
        return Err(AnstalldFel::Validering(
            "Det finns varken personalskatt eller arbetsgivaravgift att föra över".into(),
        ));
    }

    let mut rader = Vec::new();
    if k.summa_skatt_ore > 0 {
        rader.push(VerifikationRad {
            konto: KONTO_PERSONALSKATT,
            ore: k.summa_skatt_ore,
        });
    }
    if k.summa_arbetsgivaravgift_ore > 0 {
        rader.push(VerifikationRad {
            konto: KONTO_SOCIALA_SKULD,
            ore: k.summa_arbetsgivaravgift_ore,
        });
    }
    rader.push(VerifikationRad {
        konto: KONTO_SKATTEKONTO,
        ore: -total,
    });

    Ok(VerifikationUtkast {
        datum: datum.trim().to_string(),
        text: format!(
            "Skatt och arbetsgivaravgifter lön {:04}-{:02}",
            k.korning.ar, k.korning.manad
        ),
        motpart: "Skatteverket".into(),
        rader,
        en_anstalld_varning: None,
    })
}

/// Stabil `Idempotency-Key` för en lönekörnings huvudverifikation.
pub fn idempotency_key_lon(korning_id: i64) -> String {
    format!("lon-korning-{korning_id}")
}

/// Stabil `Idempotency-Key` för överföring av skatt och avgifter till 1630.
pub fn idempotency_key_skatt(korning_id: i64) -> String {
    format!("lon-skatt-{korning_id}")
}

/// HTTP-klient mot Grundboks lokala API.
#[derive(Clone)]
pub struct GrundbokKlient {
    klient: reqwest::Client,
    bas_url: String,
    token: String,
}

impl GrundbokKlient {
    pub fn ny(bas_url: &str, token: &str) -> Self {
        let klient = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("kunde inte skapa HTTP-klient");
        Self {
            klient,
            bas_url: bas_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    /// Provkör en verifikation med `?dry_run=true` i Grundbok.
    pub async fn provkor_verifikation(
        &self,
        foretag_id: i64,
        biljett: &str,
        utkast: &VerifikationUtkast,
    ) -> Result<serde_json::Value, BokforingFel> {
        let url = format!(
            "{}/api/v1/companies/{foretag_id}/commands?dry_run=true",
            self.bas_url
        );
        let kropp = serde_json::json!({
            "command": "bokfor_verifikation",
            "payload": {
                "datum": utkast.datum,
                "text": utkast.text,
                "motpart": utkast.motpart,
                "rader": utkast.rader,
            }
        });
        let svar = self
            .klient
            .post(&url)
            .bearer_auth(&self.token)
            .header("X-Plugin-Ticket", biljett)
            .json(&kropp)
            .send()
            .await
            .map_err(|e| BokforingFel::Natverk(format!("Kunde inte nå Grundbok: {e}")))?;
        tolka_svar(svar).await
    }

    /// Bokför en verifikation i Grundbok med given `Idempotency-Key`.
    pub async fn bokfor_verifikation(
        &self,
        foretag_id: i64,
        biljett: &str,
        idempotency_key: &str,
        utkast: &VerifikationUtkast,
    ) -> Result<BokfordVerifikation, BokforingFel> {
        let url = format!("{}/api/v1/companies/{foretag_id}/commands", self.bas_url);
        let kropp = serde_json::json!({
            "command": "bokfor_verifikation",
            "payload": {
                "datum": utkast.datum,
                "text": utkast.text,
                "motpart": utkast.motpart,
                "rader": utkast.rader,
            }
        });
        let svar = self
            .klient
            .post(&url)
            .bearer_auth(&self.token)
            .header("X-Plugin-Ticket", biljett)
            .header("Idempotency-Key", idempotency_key)
            .json(&kropp)
            .send()
            .await
            .map_err(|e| {
                BokforingFel::Natverk(format!(
                    "Svaret från Grundbok avbröts ({e}). Försök igen – samma Idempotency-Key förhindrar dubbel bokföring."
                ))
            })?;
        let json = tolka_svar(svar).await?;
        extrahera_verifikation(&json)
    }

    /// Kontrollerar mot Grundbok om en bokförd verifikation har blivit rättad (`rattar_id == verifikation_id`).
    pub async fn ar_verifikation_rattad(
        &self,
        foretag_id: i64,
        verifikation_id: i64,
    ) -> Result<bool, BokforingFel> {
        let url = format!("{}/api/v1/companies/{foretag_id}/vouchers", self.bas_url);
        let svar = self
            .klient
            .get(&url)
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|e| BokforingFel::Natverk(format!("Kunde inte nå Grundbok: {e}")))?;
        let json = tolka_svar(svar).await?;
        let lista = json
            .as_array()
            .or_else(|| json.get("verifikationer").and_then(|v| v.as_array()))
            .or_else(|| json.get("vouchers").and_then(|v| v.as_array()));
        let Some(poster) = lista else {
            return Ok(false);
        };
        let rattad = poster.iter().any(|p| {
            p.get("rattar_id")
                .and_then(|v| v.as_i64())
                .or_else(|| {
                    p.get("verifikation")
                        .and_then(|v| v.get("rattar_id"))
                        .and_then(|v| v.as_i64())
                })
                == Some(verifikation_id)
        });
        Ok(rattad)
    }

    /// Hämtar företagsnamn och organisationsnummer från Grundbok (med trygg reserv om anropet misslyckas).
    pub async fn hamta_foretag_info(&self, foretag_id: i64) -> (String, String) {
        let url = format!("{}/api/v1/companies/{foretag_id}", self.bas_url);
        if let Ok(svar) = self.klient.get(&url).bearer_auth(&self.token).send().await {
            if let Ok(json) = tolka_svar(svar).await {
                let namn = json
                    .get("namn")
                    .or_else(|| json.get("name"))
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("Företag #{foretag_id}"));
                let orgnr = json
                    .get("orgnr")
                    .or_else(|| json.get("org_nr"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                return (namn, orgnr);
            }
        }
        (format!("Företag #{foretag_id}"), String::new())
    }
}

async fn tolka_svar(svar: reqwest::Response) -> Result<serde_json::Value, BokforingFel> {
    let status = svar.status();
    let text = svar.text().await.map_err(|e| {
        BokforingFel::Natverk(format!(
            "Svaret från Grundbok bröts under läsning ({e}). Försök igen."
        ))
    })?;
    if status.is_success() {
        return serde_json::from_str(&text)
            .map_err(|e| BokforingFel::Natverk(format!("Ogiltigt JSON-svar från Grundbok: {e}")));
    }
    let feltext = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            v.get("error")
                .or_else(|| v.get("fel"))
                .or_else(|| v.get("message"))
                .and_then(|m| m.as_str())
                .map(String::from)
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Grundbok svarade med status {status}"));
    if matches!(status, ReqStatus::UNAUTHORIZED | ReqStatus::FORBIDDEN) {
        Err(BokforingFel::Behorighet(feltext))
    } else {
        Err(BokforingFel::Regel(feltext))
    }
}

fn extrahera_verifikation(json: &serde_json::Value) -> Result<BokfordVerifikation, BokforingFel> {
    let ver = json
        .get("result")
        .and_then(|r| r.get("verifikation").or(Some(r)))
        .or_else(|| json.get("verifikation"))
        .unwrap_or(json);

    let id = ver
        .get("id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| BokforingFel::Natverk("Svaret från Grundbok saknade verifikation-id".into()))?;

    let nummer = match (
        ver.get("serie").and_then(|v| v.as_str()),
        ver.get("nummer").and_then(|v| v.as_i64()),
    ) {
        (Some(serie), Some(nr)) => format!("{serie}{nr}"),
        _ => ver
            .get("nummer")
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or_else(|| format!("#{id}")),
    };

    Ok(BokfordVerifikation { id, nummer })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;
    use crate::db::Db;
    use crate::lonekorning::NyLonekorning;

    #[test]
    fn samlad_verifikation_saknar_namn_och_varnar_vid_en_anstalld() {
        let db = Db::i_minnet().unwrap();
        db.skapa_anstalld(
            1,
            &AnstalldInmatning {
                namn: "Hemlig Namnsson".into(),
                personnummer: "19850101-1236".into(),
                manadslon_kr: 40_000,
                skatteavdrag_kr: 11_000,
                lonekonto: 7210,
            },
        )
        .unwrap();

        let k1 = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 5,
                    utbetalningsdag: Some("2026-05-25".into()),
                },
            )
            .unwrap();
        let u1 = bygg_loneverifikation(&k1, 1930).unwrap();
        assert!(u1.en_anstalld_varning.is_some());
        let json = serde_json::to_string(&u1).unwrap();
        assert!(!json.contains("Hemlig"));
        assert!(!json.contains("19850101"));
        assert_eq!(u1.rader.iter().map(|r| r.ore).sum::<i64>(), 0);

        // Lägg till en andra anställd på konto 7010 -> ingen 1-anställd-varning, två lönekonton
        db.skapa_anstalld(
            1,
            &AnstalldInmatning {
                namn: "Andra Anställd".into(),
                personnummer: "19900375-1238".into(),
                manadslon_kr: 30_000,
                skatteavdrag_kr: 8_000,
                lonekonto: 7010,
            },
        )
        .unwrap();
        let k2 = db
            .skapa_lonekorning(
                1,
                &NyLonekorning {
                    ar: 2026,
                    manad: 6,
                    utbetalningsdag: Some("2026-06-25".into()),
                },
            )
            .unwrap();
        let u2 = bygg_loneverifikation(&k2, 1930).unwrap();
        assert!(u2.en_anstalld_varning.is_none());
        assert_eq!(u2.rader.iter().map(|r| r.ore).sum::<i64>(), 0);
        assert!(u2.rader.iter().any(|r| r.konto == 7010 && r.ore == 3_000_000));
        assert!(u2.rader.iter().any(|r| r.konto == 7210 && r.ore == 4_000_000));
        assert!(u2.rader.iter().any(|r| r.konto == 2710 && r.ore == -1_900_000));
        assert!(u2.rader.iter().any(|r| r.konto == 1930 && r.ore == -5_100_000));
        assert!(u2.rader.iter().any(|r| r.konto == 7510 && r.ore > 0));
        assert!(u2.rader.iter().any(|r| r.konto == 2731 && r.ore < 0));

        // Skatteöverföring till 1630 balanserar
        let skatt = bygg_skatteoverforing(&k2, "2026-07-12").unwrap();
        assert_eq!(skatt.rader.iter().map(|r| r.ore).sum::<i64>(), 0);
        assert!(skatt.rader.iter().any(|r| r.konto == 2710 && r.ore == 1_900_000));
        assert!(skatt.rader.iter().any(|r| r.konto == 2731 && r.ore > 0));
        assert!(skatt.rader.iter().any(|r| r.konto == 1630 && r.ore < 0));
    }
}
