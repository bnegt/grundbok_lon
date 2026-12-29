//! Generering av XML-fil för arbetsgivardeklaration på individnivå (AGI) enligt
//! Skatteverkets tekniska beskrivning (schema `infoForBeskattning/1.1`, `Arbetsgivardeklaration`).
//!
//! Användaren laddar ner XML-filen och laddar upp den själv hos Skatteverket.

use std::fmt::Write as _;

use crate::agi::AgiManad;
use crate::anstalld::AnstalldFel;

/// Avsändar- och kontaktuppgifter till AGI XML-filen.
#[derive(Debug, Clone)]
pub struct AgiAvsandare {
    /// Arbetsgivarens organisationsnummer (10 eller 12 siffror, t.ex. `556123-4567`).
    pub orgnr: String,
    pub kontakt_namn: String,
    pub kontakt_telefon: String,
    pub kontakt_epost: String,
    /// Tidpunkt i ISO-format `ÅÅÅÅ-MM-DDTHH:MM:SS`.
    pub skapad: String,
}

/// Normaliserar ett organisationsnummer till Skatteverkets 12-siffriga format (t.ex. `165561234567`).
pub fn normalisera_orgnr_12(orgnr: &str) -> Result<String, AnstalldFel> {
    let siffror: String = orgnr.chars().filter(|c| c.is_ascii_digit()).collect();
    match siffror.len() {
        10 => Ok(format!("16{siffror}")),
        12 => Ok(siffror),
        _ => Err(AnstalldFel::Validering(
            "Organisationsnummer måste bestå av 10 eller 12 siffror för AGI-fil".into(),
        )),
    }
}

/// Skapar en komplett AGI XML-fil enligt Skatteverkets tekniska beskrivning.
pub fn generera_agi_xml(
    agi: &AgiManad,
    avsandare: &AgiAvsandare,
) -> Result<String, AnstalldFel> {
    let orgnr12 = normalisera_orgnr_12(&avsandare.orgnr)?;
    let period = format!("{:04}{:02}", agi.ar, agi.manad);
    let kontakt_namn = escapa_xml(avsandare.kontakt_namn.trim());
    let kontakt_tel = escapa_xml(avsandare.kontakt_telefon.trim());
    let kontakt_epost = escapa_xml(avsandare.kontakt_epost.trim());
    let skapad = escapa_xml(avsandare.skapad.trim());

    let mut xml = String::with_capacity(2048);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str(
        "<Skatteverket xmlns=\"http://xmls.skatteverket.se/se/skatteverket/ai/instans/infoForBeskattning/1.1\" \
         xmlns:agd=\"http://xmls.skatteverket.se/se/skatteverket/ai/komponent/infoForBeskattning/1.1\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         omrade=\"Arbetsgivardeklaration\">\n",
    );

    // Avsändare
    let _ = writeln!(xml, "  <agd:Avsandare>");
    let _ = writeln!(xml, "    <agd:Programnamn>Grundbok Lön</agd:Programnamn>");
    let _ = writeln!(
        xml,
        "    <agd:Organisationsnummer>{orgnr12}</agd:Organisationsnummer>"
    );
    let _ = writeln!(xml, "    <agd:TekniskKontaktperson>");
    let _ = writeln!(xml, "      <agd:Namn>{kontakt_namn}</agd:Namn>");
    let _ = writeln!(xml, "      <agd:Telefon>{kontakt_tel}</agd:Telefon>");
    let _ = writeln!(xml, "      <agd:Epostadress>{kontakt_epost}</agd:Epostadress>");
    let _ = writeln!(xml, "    </agd:TekniskKontaktperson>");
    let _ = writeln!(xml, "    <agd:Skapad>{skapad}</agd:Skapad>");
    let _ = writeln!(xml, "  </agd:Avsandare>");

    // Blankettgemensamt
    let _ = writeln!(xml, "  <agd:Blankettgemensamt>");
    let _ = writeln!(xml, "    <agd:Arbetsgivare>");
    let _ = writeln!(
        xml,
        "      <agd:AgRegistreradId>{orgnr12}</agd:AgRegistreradId>"
    );
    let _ = writeln!(xml, "      <agd:Kontaktperson>");
    let _ = writeln!(xml, "        <agd:Namn>{kontakt_namn}</agd:Namn>");
    let _ = writeln!(xml, "        <agd:Telefon>{kontakt_tel}</agd:Telefon>");
    let _ = writeln!(
        xml,
        "        <agd:Epostadress>{kontakt_epost}</agd:Epostadress>"
    );
    let _ = writeln!(xml, "      </agd:Kontaktperson>");
    let _ = writeln!(xml, "    </agd:Arbetsgivare>");
    let _ = writeln!(xml, "  </agd:Blankettgemensamt>");

    // Huvuduppgift (HU)
    let _ = writeln!(xml, "  <agd:Blankett>");
    let _ = writeln!(xml, "    <agd:Arendeinformation>");
    let _ = writeln!(xml, "      <agd:Arendeagare>{orgnr12}</agd:Arendeagare>");
    let _ = writeln!(xml, "      <agd:Period>{period}</agd:Period>");
    let _ = writeln!(xml, "    </agd:Arendeinformation>");
    let _ = writeln!(xml, "    <agd:Blankettinnehall>");
    let _ = writeln!(xml, "      <agd:HU>");
    let _ = writeln!(xml, "        <agd:ArbetsgivareHUVUD>");
    let _ = writeln!(
        xml,
        "          <agd:AgRegistreradId faltkod=\"201\">{orgnr12}</agd:AgRegistreradId>"
    );
    let _ = writeln!(xml, "        </agd:ArbetsgivareHUVUD>");
    let _ = writeln!(
        xml,
        "        <agd:RedovisningsPeriod faltkod=\"006\">{period}</agd:RedovisningsPeriod>"
    );
    let _ = writeln!(
        xml,
        "        <agd:SummaArbAvgSlf faltkod=\"487\">{}</agd:SummaArbAvgSlf>",
        agi.ruta_487_kr
    );
    let _ = writeln!(
        xml,
        "        <agd:SummaSkatteavdr faltkod=\"497\">{}</agd:SummaSkatteavdr>",
        agi.ruta_497_kr
    );
    let _ = writeln!(xml, "      </agd:HU>");
    let _ = writeln!(xml, "    </agd:Blankettinnehall>");
    let _ = writeln!(xml, "  </agd:Blankett>");

    // Individuppgifter (IU) – en blankett per anställd
    for (idx, ind) in agi.individuppgifter.iter().enumerate() {
        let pnr12: String = ind
            .personnummer
            .as_str()
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let specnr = idx + 1;

        let _ = writeln!(xml, "  <agd:Blankett>");
        let _ = writeln!(xml, "    <agd:Arendeinformation>");
        let _ = writeln!(xml, "      <agd:Arendeagare>{orgnr12}</agd:Arendeagare>");
        let _ = writeln!(xml, "      <agd:Period>{period}</agd:Period>");
        let _ = writeln!(xml, "    </agd:Arendeinformation>");
        let _ = writeln!(xml, "    <agd:Blankettinnehall>");
        let _ = writeln!(xml, "      <agd:IU>");
        let _ = writeln!(xml, "        <agd:ArbetsgivareIUGROUP>");
        let _ = writeln!(
            xml,
            "          <agd:AgRegistreradId faltkod=\"201\">{orgnr12}</agd:AgRegistreradId>"
        );
        let _ = writeln!(xml, "        </agd:ArbetsgivareIUGROUP>");
        let _ = writeln!(xml, "        <agd:BetalningsmottagareIUGROUP>");
        let _ = writeln!(xml, "          <agd:BetalningsmottagareIDChoice>");
        let _ = writeln!(
            xml,
            "            <agd:BetalningsmottagarId faltkod=\"215\">{pnr12}</agd:BetalningsmottagarId>"
        );
        let _ = writeln!(xml, "          </agd:BetalningsmottagareIDChoice>");
        let _ = writeln!(xml, "        </agd:BetalningsmottagareIUGROUP>");
        let _ = writeln!(
            xml,
            "        <agd:RedovisningsPeriod faltkod=\"006\">{period}</agd:RedovisningsPeriod>"
        );
        let _ = writeln!(
            xml,
            "        <agd:Specifikationsnummer faltkod=\"570\">{specnr}</agd:Specifikationsnummer>"
        );
        if ind.ruta_011_kr > 0 {
            let _ = writeln!(
                xml,
                "        <agd:KontantErsattningUlagAG faltkod=\"011\">{}</agd:KontantErsattningUlagAG>",
                ind.ruta_011_kr
            );
        }
        if ind.ruta_012_kr > 0 {
            let _ = writeln!(
                xml,
                "        <agd:SkatteplOvrigaFormanerUlagAG faltkod=\"012\">{}</agd:SkatteplOvrigaFormanerUlagAG>",
                ind.ruta_012_kr
            );
        }
        if ind.ruta_013_kr > 0 {
            let _ = writeln!(
                xml,
                "        <agd:SkatteplBilformanUlagAG faltkod=\"013\">{}</agd:SkatteplBilformanUlagAG>",
                ind.ruta_013_kr
            );
        }
        if ind.ruta_042_kost {
            let _ = writeln!(xml, "        <agd:Kost faltkod=\"042\">1</agd:Kost>");
        }
        if ind.ruta_001_kr > 0 {
            let _ = writeln!(
                xml,
                "        <agd:AvdrPrelSkatt faltkod=\"001\">{}</agd:AvdrPrelSkatt>",
                ind.ruta_001_kr
            );
        }
        let _ = writeln!(xml, "      </agd:IU>");
        let _ = writeln!(xml, "    </agd:Blankettinnehall>");
        let _ = writeln!(xml, "  </agd:Blankett>");
    }

    xml.push_str("</Skatteverket>\n");
    Ok(xml)
}

fn escapa_xml(s: &str) -> String {
    let mut ut = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => ut.push_str("&amp;"),
            '<' => ut.push_str("&lt;"),
            '>' => ut.push_str("&gt;"),
            '"' => ut.push_str("&quot;"),
            '\'' => ut.push_str("&apos;"),
            _ => ut.push(c),
        }
    }
    ut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anstalld::AnstalldInmatning;
    use crate::db::Db;
    use crate::forman::{FormanInmatning, FormanTyp, FormanerRadInmatning};
    use crate::lonekorning::NyLonekorning;

    #[test]
    fn genererar_giltig_agi_xml_med_hu_och_iu_och_formaner() {
        let db = Db::i_minnet().unwrap();
        db.skapa_anstalld(
            1,
            &AnstalldInmatning {
                namn: "Anna Testsson".into(),
                personnummer: "19850101-1236".into(),
                manadslon_kr: 40_000,
                skatteavdrag_kr: 11_000,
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
        db.registrera_formaner(
            1,
            k.korning.id,
            k.rader[0].id,
            &FormanerRadInmatning {
                poster: vec![
                    FormanInmatning {
                        typ: FormanTyp::Bil,
                        beskrivning: "Tjänstebil".into(),
                        belopp_kr: 5_000,
                    },
                    FormanInmatning {
                        typ: FormanTyp::Kost,
                        beskrivning: "Lunch".into(),
                        belopp_kr: 1_000,
                    },
                ],
            },
        )
        .unwrap();
        db.markera_granskad(1, k.korning.id).unwrap();
        db.markera_bokford(1, k.korning.id, Some(1), Some("A1"))
            .unwrap();

        let agi = db.berakna_agi_manad(1, 2026, 5).unwrap();
        let xml = generera_agi_xml(
            &agi,
            &AgiAvsandare {
                orgnr: "556123-4567".into(),
                kontakt_namn: "Bengt & Co".into(),
                kontakt_telefon: "08-123456".into(),
                kontakt_epost: "lon@exempel.se".into(),
                skapad: "2026-06-01T10:00:00".into(),
            },
        )
        .unwrap();

        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("omrade=\"Arbetsgivardeklaration\""));
        assert!(xml.contains("<agd:Organisationsnummer>165561234567</agd:Organisationsnummer>"));
        assert!(xml.contains("Bengt &amp; Co"));
        assert!(xml.contains("<agd:RedovisningsPeriod faltkod=\"006\">202605</agd:RedovisningsPeriod>"));
        assert!(xml.contains("<agd:SummaArbAvgSlf faltkod=\"487\">14453</agd:SummaArbAvgSlf>"));
        assert!(xml.contains("<agd:SummaSkatteavdr faltkod=\"497\">11000</agd:SummaSkatteavdr>"));
        assert!(xml.contains("<agd:BetalningsmottagarId faltkod=\"215\">198501011236</agd:BetalningsmottagarId>"));
        assert!(xml.contains("<agd:KontantErsattningUlagAG faltkod=\"011\">40000</agd:KontantErsattningUlagAG>"));
        assert!(xml.contains("<agd:SkatteplOvrigaFormanerUlagAG faltkod=\"012\">1000</agd:SkatteplOvrigaFormanerUlagAG>"));
        assert!(xml.contains("<agd:SkatteplBilformanUlagAG faltkod=\"013\">5000</agd:SkatteplBilformanUlagAG>"));
        assert!(xml.contains("<agd:Kost faltkod=\"042\">1</agd:Kost>"));
        assert!(xml.contains("<agd:AvdrPrelSkatt faltkod=\"001\">11000</agd:AvdrPrelSkatt>"));
    }

    #[test]
    fn noll_agi_ger_hu_utan_iu_och_ogiltigt_orgnr_nekas() {
        let db = Db::i_minnet().unwrap();
        let agi = db.berakna_agi_manad(1, 2026, 1).unwrap();
        let xml = generera_agi_xml(
            &agi,
            &AgiAvsandare {
                orgnr: "556123-4567".into(),
                kontakt_namn: "Kontakt".into(),
                kontakt_telefon: "".into(),
                kontakt_epost: "".into(),
                skapad: "2026-02-01T10:00:00".into(),
            },
        )
        .unwrap();
        assert!(xml.contains("<agd:HU>"));
        assert!(!xml.contains("<agd:IU>"));

        assert!(normalisera_orgnr_12("123").is_err());
    }
}
