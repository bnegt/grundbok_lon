//! Arbetsgivaravgiftssatser per år och födelseår.
//!
//! Samma källa och avrundningsregler som i `bnegt/grundbok#311` (`egen_lon.rs`):
//! - Skatteverket: "Arbetsgivaravgifter" (2026 och 2027)
//!   - Ordinarie avgift: 31,42 %
//!   - Ålderspensionsavgift (äldre): 10,21 % för födda 1938–1958 (2026) resp. 1938–1959 (2027)
//!   - Födda 1937 eller tidigare: 0 %
//!   - Tillfällig nedsättning för unga (1 april 2026 – 30 september 2027):
//!     20,81 % upp till 25 000 kr/månad och 31,42 % på överskjutande del för födda 2003–2007
//!     under april–december 2026 resp. födda 2004–2008 under januari–september 2027.
//! - Avrundning: belopp anges i hela kronor där öretal faller bort per procentsats före summering.

/// Beloppsgräns per kalendermånad (25 000 kr) för tillfälligt nedsatt arbetsgivaravgift för unga.
pub const UNG_GRANS_KR: i64 = 25_000;

/// Avgiftssatser i räntepunkter (1/100 procent, t.ex. 31,42 % = 3142) för ett kalenderår.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArSatser {
    /// Födelseår t.o.m. detta ger 0 % (1937).
    pub noll_tom: i32,
    /// Födelseår t.o.m. detta (och över `noll_tom`) ger `aldre_bps` (10,21 %).
    pub aldre_tom: i32,
    pub ordinarie_bps: i64,
    pub aldre_bps: i64,
    /// Tillfällig ungdomsnedsättning: `(fodd_fran, fodd_tom, manad_fran, manad_tom, ung_bps)`.
    pub ung: Option<(i32, i32, u32, u32, i64)>,
}

/// Resultat av avgiftsberäkning för en anställd under en månad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvgiftResultat {
    /// Beräknad arbetsgivaravgift i ören (avrundad nedåt till hela kronor per sats).
    pub avgift_ore: i64,
    /// Kort beskrivning av vilken sats som användes.
    pub text: String,
    /// Underlag i hela kronor per avgiftsgrupp (används även i AGI-sammanställningen).
    pub ordinarie_underlag_kr: i64,
    pub ung_underlag_kr: i64,
    pub aldre_underlag_kr: i64,
    pub noll_underlag_kr: i64,
}

/// Hämtar arbetsgivaravgiftssatser för angivet kalenderår.
/// Returnerar fel om satser saknas för året så att lönekörningen stoppas.
pub fn satser_for_ar(ar: i32) -> Result<ArSatser, String> {
    match ar {
        2026 => Ok(ArSatser {
            noll_tom: 1937,
            aldre_tom: 1958,
            ordinarie_bps: 3142,
            aldre_bps: 1021,
            ung: Some((2003, 2007, 4, 12, 2081)),
        }),
        2027 => Ok(ArSatser {
            noll_tom: 1937,
            aldre_tom: 1959,
            ordinarie_bps: 3142,
            aldre_bps: 1021,
            ung: Some((2004, 2008, 1, 9, 2081)),
        }),
        _ => Err(format!(
            "Arbetsgivaravgiftssatser saknas för år {ar}. Uppdatera Grundbok Lön innan du kör lön för det året."
        )),
    }
}

/// Beräknar arbetsgivaravgiften i ören för en anställd under given månad.
pub fn berakna_arbetsgivaravgift(
    ar: i32,
    manad: u32,
    fodelsear: i32,
    brutto_ore: i64,
) -> Result<AvgiftResultat, String> {
    if !(1..=12).contains(&manad) {
        return Err("Ogiltig månad (1–12)".into());
    }
    if brutto_ore < 0 {
        return Err("Bruttolönen kan inte vara negativ".into());
    }
    let s = satser_for_ar(ar)?;
    // Underlaget i AGI anges i hela kronor där öretal faller bort.
    let underlag_kr = brutto_ore / 100;

    if fodelsear <= s.noll_tom {
        return Ok(AvgiftResultat {
            avgift_ore: 0,
            text: "0 % (född 1937 eller tidigare)".into(),
            ordinarie_underlag_kr: 0,
            ung_underlag_kr: 0,
            aldre_underlag_kr: 0,
            noll_underlag_kr: underlag_kr,
        });
    }

    if fodelsear <= s.aldre_tom {
        let avgift_kr = (underlag_kr * s.aldre_bps) / 10_000;
        return Ok(AvgiftResultat {
            avgift_ore: avgift_kr * 100,
            text: format!("10,21 % (ålderspensionsavgift, född 1938–{})", s.aldre_tom),
            ordinarie_underlag_kr: 0,
            ung_underlag_kr: 0,
            aldre_underlag_kr: underlag_kr,
            noll_underlag_kr: 0,
        });
    }

    if let Some((f_fran, f_tom, m_fran, m_tom, ung_bps)) = s.ung {
        if (f_fran..=f_tom).contains(&fodelsear) && (m_fran..=m_tom).contains(&manad) {
            let nedsatt_del = underlag_kr.min(UNG_GRANS_KR);
            let over_del = (underlag_kr - UNG_GRANS_KR).max(0);
            let avgift_nedsatt_kr = (nedsatt_del * ung_bps) / 10_000;
            let avgift_over_kr = (over_del * s.ordinarie_bps) / 10_000;
            let total_kr = avgift_nedsatt_kr + avgift_over_kr;
            let text = if over_del > 0 {
                format!(
                    "20,81 % upp till {UNG_GRANS_KR} kr, 31,42 % över (ung född {f_fran}–{f_tom})"
                )
            } else {
                format!("20,81 % (nedsatt avgift för ung född {f_fran}–{f_tom})")
            };
            return Ok(AvgiftResultat {
                avgift_ore: total_kr * 100,
                text,
                ordinarie_underlag_kr: over_del,
                ung_underlag_kr: nedsatt_del,
                aldre_underlag_kr: 0,
                noll_underlag_kr: 0,
            });
        }
    }

    let avgift_kr = (underlag_kr * s.ordinarie_bps) / 10_000;
    Ok(AvgiftResultat {
        avgift_ore: avgift_kr * 100,
        text: "31,42 % (ordinarie arbetsgivaravgift)".into(),
        ordinarie_underlag_kr: underlag_kr,
        ung_underlag_kr: 0,
        aldre_underlag_kr: 0,
        noll_underlag_kr: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alla_avgiftsgrupper_2026() {
        // 0 % (född 1937 eller tidigare)
        let noll = berakna_arbetsgivaravgift(2026, 5, 1937, 3_000_000).unwrap();
        assert_eq!(noll.avgift_ore, 0);
        assert_eq!(noll.noll_underlag_kr, 30_000);

        // 10,21 % (född 1938–1958 under 2026): 30 000 * 10,21 % = 3 063 kr
        let aldre = berakna_arbetsgivaravgift(2026, 5, 1958, 3_000_000).unwrap();
        assert_eq!(aldre.avgift_ore, 306_300);
        assert_eq!(aldre.aldre_underlag_kr, 30_000);

        // Född 1959 har ordinarie 31,42 % under 2026: 30 000 * 31,42 % = 9 426 kr
        let ord_59 = berakna_arbetsgivaravgift(2026, 5, 1959, 3_000_000).unwrap();
        assert_eq!(ord_59.avgift_ore, 942_600);
        assert_eq!(ord_59.ordinarie_underlag_kr, 30_000);

        // Ordinarie (född 1985): 40 000 * 31,42 % = 12 568 kr
        let ord = berakna_arbetsgivaravgift(2026, 5, 1985, 4_000_000).unwrap();
        assert_eq!(ord.avgift_ore, 1_256_800);

        // Ung född 2005 i mars 2026 (före 1 april) -> ordinarie 31,42 %
        let ung_mars = berakna_arbetsgivaravgift(2026, 3, 2005, 2_000_000).unwrap();
        assert_eq!(ung_mars.avgift_ore, 628_400);
    }

    #[test]
    fn gransen_vid_25000_kr_for_unga() {
        // Under 25 000 kr (20 000 kr): 20 000 * 20,81 % = 4 162 kr
        let under = berakna_arbetsgivaravgift(2026, 4, 2005, 2_000_000).unwrap();
        assert_eq!(under.avgift_ore, 416_200);
        assert_eq!(under.ung_underlag_kr, 20_000);
        assert_eq!(under.ordinarie_underlag_kr, 0);

        // Exakt 25 000 kr: 25 000 * 20,81 % = 5 202,50 -> avrundas nedåt till 5 202 kr
        let exakt = berakna_arbetsgivaravgift(2026, 4, 2005, 2_500_000).unwrap();
        assert_eq!(exakt.avgift_ore, 520_200);
        assert_eq!(exakt.ung_underlag_kr, 25_000);
        assert_eq!(exakt.ordinarie_underlag_kr, 0);

        // Över 25 000 kr (35 000 kr):
        // 25 000 * 20,81 % = 5 202 kr + 10 000 * 31,42 % = 3 142 kr -> totalt 8 344 kr
        let over = berakna_arbetsgivaravgift(2026, 4, 2005, 3_500_000).unwrap();
        assert_eq!(over.avgift_ore, 834_400);
        assert_eq!(over.ung_underlag_kr, 25_000);
        assert_eq!(over.ordinarie_underlag_kr, 10_000);
    }

    #[test]
    fn satser_2027_och_saknat_ar_stoppar_korningen() {
        // 2027: född 1959 får 10,21 %
        let aldre_27 = berakna_arbetsgivaravgift(2027, 2, 1959, 3_000_000).unwrap();
        assert_eq!(aldre_27.avgift_ore, 306_300);

        // 2027: ung född 2008 i september -> 20,81 %, i oktober -> 31,42 %
        let ung_sep = berakna_arbetsgivaravgift(2027, 9, 2008, 2_000_000).unwrap();
        assert_eq!(ung_sep.avgift_ore, 416_200);
        let ung_okt = berakna_arbetsgivaravgift(2027, 10, 2008, 2_000_000).unwrap();
        assert_eq!(ung_okt.avgift_ore, 628_400);

        // Saknat år (2028) -> fel
        assert!(berakna_arbetsgivaravgift(2028, 1, 1985, 3_000_000).is_err());
    }
}
