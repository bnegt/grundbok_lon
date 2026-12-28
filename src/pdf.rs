//! Generering av lönebesked som PDF 1.4 (en sida per anställd, WinAnsiEncoding för å/ä/ö).

use std::fmt::Write as _;
use std::io::Write as _;

/// Indata för ett färdigt lönebesked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LonebeskedData {
    pub arbetsgivare: String,
    pub orgnr: String,
    pub ar: i32,
    pub manad: u32,
    pub utbetalningsdag: String,
    pub anstalld_namn: String,
    pub brutto_ore: i64,
    pub skatt_ore: i64,
    pub netto_ore: i64,
    pub arbetsgivaravgift_ore: i64,
    pub avgift_text: String,
    pub ack_brutto_ore: i64,
    pub ack_skatt_ore: i64,
    pub ack_netto_ore: i64,
}

const VANSTER: f32 = 50.0;
const HOGER: f32 = 545.0;

struct PdfSida {
    buf: Vec<u8>,
}

impl PdfSida {
    fn ny() -> Self {
        Self { buf: Vec::new() }
    }

    fn text(&mut self, font: &str, storlek: f32, x: f32, y: f32, text: &str) {
        let kodad = koda_pdf_strang(text);
        let _ = writeln!(
            self.buf,
            "BT /{font} {storlek:.1} Tf {x:.1} {y:.1} Td ({kodad}) Tj ET"
        );
    }

    fn hline(&mut self, x1: f32, x2: f32, y: f32) {
        let _ = writeln!(
            self.buf,
            "0.5 w {x1:.1} {y:.1} m {x2:.1} {y:.1} l S"
        );
    }
}

/// Skapar en enkelsidig PDF för ett lönebesked.
pub fn lonebesked_pdf(data: &LonebeskedData) -> Vec<u8> {
    let sida = rendera_lonebesked_sida(data);
    bygg_pdf(&[sida])
}

/// Skapar en flersidig PDF med ett lönebesked per sida (för nedladdning av alla på en gång).
pub fn alla_lonebesked_pdf(poster: &[LonebeskedData]) -> Vec<u8> {
    let sidor: Vec<Vec<u8>> = poster.iter().map(rendera_lonebesked_sida).collect();
    bygg_pdf(&sidor)
}

fn rendera_lonebesked_sida(b: &LonebeskedData) -> Vec<u8> {
    let mut c = PdfSida::ny();

    c.text("F2", 18.0, VANSTER, 785.0, "Lönebesked");
    c.text(
        "F1",
        10.5,
        HOGER - 165.0,
        785.0,
        &format!("Period: {:04}-{:02}", b.ar, b.manad),
    );
    c.text(
        "F1",
        10.5,
        HOGER - 165.0,
        770.0,
        &format!("Utbetalningsdag: {}", b.utbetalningsdag),
    );

    // Arbetsgivare (vänster kolumn, radbrytning för långa namn)
    c.text("F2", 10.0, VANSTER, 745.0, "Arbetsgivare");
    let mut y_v = 731.0;
    for rad in radbryt(&b.arbetsgivare, 38) {
        c.text("F1", 10.0, VANSTER, y_v, &rad);
        y_v -= 13.0;
    }
    if !b.orgnr.trim().is_empty() {
        c.text("F1", 10.0, VANSTER, y_v, &format!("Org.nr: {}", b.orgnr));
        y_v -= 13.0;
    }

    // Anställd (höger kolumn, radbrytning för långa namn)
    c.text("F2", 10.0, 310.0, 745.0, "Anställd");
    let mut y_h = 731.0;
    for rad in radbryt(&b.anstalld_namn, 36) {
        c.text("F1", 10.0, 310.0, y_h, &rad);
        y_h -= 13.0;
    }

    let mut y = y_v.min(y_h) - 18.0;
    c.hline(VANSTER, HOGER, y);
    y -= 16.0;
    c.text("F2", 10.0, VANSTER, y, "Specifikation");
    c.text("F2", 10.0, HOGER - 95.0, y, "Belopp (kr)");
    y -= 8.0;
    c.hline(VANSTER, HOGER, y);

    let rader = [
        ("Bruttolön (månadslön)", format!("{} kr", formatera_kr(b.brutto_ore))),
        (
            "Preliminärskatteavdrag",
            format!("-{} kr", formatera_kr(b.skatt_ore)),
        ),
    ];
    for (etikett, belopp) in rader {
        y -= 18.0;
        c.text("F1", 10.5, VANSTER, y, etikett);
        c.text("F1", 10.5, HOGER - 95.0, y, &belopp);
    }

    y -= 12.0;
    c.hline(VANSTER, HOGER, y);
    y -= 20.0;
    c.text("F2", 12.0, VANSTER, y, "Att utbetala (nettolön)");
    c.text(
        "F2",
        12.0,
        HOGER - 95.0,
        y,
        &format!("{} kr", formatera_kr(b.netto_ore)),
    );
    y -= 10.0;
    c.hline(VANSTER, HOGER, y);

    y -= 26.0;
    c.text("F2", 10.0, VANSTER, y, "Arbetsgivaravgifter (betalas av arbetsgivaren)");
    y -= 15.0;
    let avgift_rader = radbryt(&b.avgift_text, 62);
    for (i, rad) in avgift_rader.iter().enumerate() {
        c.text("F1", 9.5, VANSTER, y, rad);
        if i == 0 {
            c.text(
                "F1",
                10.0,
                HOGER - 95.0,
                y,
                &format!("{} kr", formatera_kr(b.arbetsgivaravgift_ore)),
            );
        }
        y -= 13.0;
    }

    y -= 20.0;
    c.text(
        "F2",
        10.0,
        VANSTER,
        y,
        &format!("Summor hittills under {}", b.ar),
    );
    y -= 16.0;
    for (etikett, belopp) in [
        ("Bruttolön hittills i år", formatera_kr(b.ack_brutto_ore)),
        ("Avdragen skatt hittills i år", formatera_kr(b.ack_skatt_ore)),
        ("Utbetald nettolön hittills i år", formatera_kr(b.ack_netto_ore)),
    ] {
        c.text("F1", 10.0, VANSTER, y, etikett);
        c.text("F1", 10.0, HOGER - 95.0, y, &format!("{belopp} kr"));
        y -= 15.0;
    }

    c.buf
}

fn formatera_kr(ore: i64) -> String {
    let kr = ore / 100;
    let negativ = kr < 0;
    let s = kr.abs().to_string();
    let mut ut = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            ut.push(' ');
        }
        ut.push(c);
    }
    let formatted: String = ut.chars().rev().collect();
    if negativ {
        format!("-{formatted}")
    } else {
        formatted
    }
}

/// Radbryter långa namn och texter utan att klippa ord i onödan.
pub fn radbryt(text: &str, max_tecken: usize) -> Vec<String> {
    let max_tecken = max_tecken.max(8);
    let mut rader = Vec::new();
    let mut aktuell = String::new();

    for ord in text.split_whitespace() {
        let ord_len = ord.chars().count();
        let akt_len = aktuell.chars().count();
        if akt_len == 0 {
            if ord_len <= max_tecken {
                aktuell.push_str(ord);
            } else {
                // Dela ett extremt långt ord utan mellanslag
                let mut bit = String::new();
                for c in ord.chars() {
                    if bit.chars().count() >= max_tecken {
                        rader.push(bit);
                        bit = String::new();
                    }
                    bit.push(c);
                }
                aktuell = bit;
            }
        } else if akt_len + 1 + ord_len <= max_tecken {
            aktuell.push(' ');
            aktuell.push_str(ord);
        } else {
            rader.push(aktuell);
            aktuell = String::new();
            if ord_len <= max_tecken {
                aktuell.push_str(ord);
            } else {
                let mut bit = String::new();
                for c in ord.chars() {
                    if bit.chars().count() >= max_tecken {
                        rader.push(bit);
                        bit = String::new();
                    }
                    bit.push(c);
                }
                aktuell = bit;
            }
        }
    }
    if !aktuell.is_empty() || rader.is_empty() {
        rader.push(aktuell);
    }
    rader
}

/// Kodar UTF-8-text till WinAnsiEncoding för PDF-strängar med stöd för å, ä, ö, Å, Ä, Ö m.fl.
fn koda_pdf_strang(text: &str) -> String {
    let mut ut = String::with_capacity(text.len());
    for c in text.chars() {
        let byte = unicode_till_winansi(c);
        match byte {
            b'(' => ut.push_str("\\("),
            b')' => ut.push_str("\\)"),
            b'\\' => ut.push_str("\\\\"),
            0x20..=0x7E => ut.push(byte as char),
            b => {
                let _ = write!(ut, "\\{b:03o}");
            }
        }
    }
    ut
}

fn unicode_till_winansi(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        '\u{00A0}'..='\u{00FF}' => c as u8, // Inkluderar Å(C5), Ä(C4), Ö(D6), å(E5), ä(E4), ö(F6), é(E9) m.fl.
        '–' => 0x96,
        '—' => 0x97,
        '€' => 0x80,
        '’' | '‘' => b'\'',
        '”' | '“' => b'"',
        _ => b'?',
    }
}

/// Bygger en komplett PDF 1.4-fil med en eller flera A4-sidor.
fn bygg_pdf(sidor: &[Vec<u8>]) -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    // Objektnumrering:
    // 1: Catalog
    // 2: Pages
    // 3: Font F1 (Helvetica / WinAnsiEncoding)
    // 4: Font F2 (Helvetica-Bold / WinAnsiEncoding)
    // För varje sida i (0..n):
    //   5 + 2*i     : Page
    //   5 + 2*i + 1 : Content stream
    let antal = sidor.len();
    let total_obj = 4 + antal * 2;
    let mut offsets: Vec<usize> = Vec::with_capacity(total_obj + 1);
    offsets.push(0);

    let kids: String = (0..antal)
        .map(|i| format!("{} 0 R", 5 + 2 * i))
        .collect::<Vec<_>>()
        .join(" ");

    let mut lagg_till = |innehall: &[u8]| {
        let nr = offsets.len();
        offsets.push(pdf.len());
        let _ = writeln!(pdf, "{nr} 0 obj");
        pdf.extend_from_slice(innehall);
        pdf.extend_from_slice(b"\nendobj\n");
    };

    lagg_till(b"<< /Type /Catalog /Pages 2 0 R >>");
    lagg_till(format!("<< /Type /Pages /Kids [ {kids} ] /Count {antal} >>").as_bytes());
    lagg_till(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
    lagg_till(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
    );

    for (i, innehall) in sidor.iter().enumerate() {
        let stream_nr = 5 + 2 * i + 1;
        let page_obj = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {stream_nr} 0 R >>"
        );
        lagg_till(page_obj.as_bytes());

        let mut stream_obj = Vec::new();
        let _ = write!(stream_obj, "<< /Length {} >>\nstream\n", innehall.len());
        stream_obj.extend_from_slice(innehall);
        stream_obj.extend_from_slice(b"\nendstream");
        lagg_till(&stream_obj);
    }

    let xref_pos = pdf.len();
    let _ = writeln!(pdf, "xref\n0 {}", total_obj + 1);
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for &off in &offsets[1..] {
        let _ = writeln!(pdf, "{off:010} 00000 n ");
    }
    let _ = writeln!(
        pdf,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF",
        total_obj + 1
    );
    pdf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exempel_besked(namn: &str) -> LonebeskedData {
        LonebeskedData {
            arbetsgivare: "Åkersberga Överväxel & Änglar AB".into(),
            orgnr: "556123-4567".into(),
            ar: 2026,
            manad: 5,
            utbetalningsdag: "2026-05-25".into(),
            anstalld_namn: namn.into(),
            brutto_ore: 4_000_000,
            skatt_ore: 1_100_000,
            netto_ore: 2_900_000,
            arbetsgivaravgift_ore: 1_256_800,
            avgift_text: "31,42 % (ordinarie arbetsgivaravgift)".into(),
            ack_brutto_ore: 20_000_000,
            ack_skatt_ore: 5_500_000,
            ack_netto_ore: 14_500_000,
        }
    }

    #[test]
    fn skapar_giltig_pdf_med_aa_ae_oe_och_langa_namn() {
        let langt_namn = "Åsa-Örjan Ängström-Långstrump-af-Klintberg-Östergötland";
        let bytes = lonebesked_pdf(&exempel_besked(langt_namn));
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(bytes.ends_with(b"%%EOF\n"));

        let text = String::from_utf8_lossy(&bytes);
        // WinAnsiEncoding ska anges på fonterna och å/ä/ö kodas som oktalt (\345, \344, \366, \305, \304, \326)
        assert!(text.contains("/Encoding /WinAnsiEncoding"));
        assert!(text.contains("\\305")); // Å
        assert!(text.contains("\\304")); // Ä
        assert!(text.contains("\\326")); // Ö
        assert!(text.contains("\\366")); // ö (Lönebesked)

        // Långt namn ska radbrytas i flera rader
        let rader = radbryt(langt_namn, 36);
        assert!(rader.len() >= 2);
        assert!(rader.iter().all(|r| r.chars().count() <= 36));
    }

    #[test]
    fn flersidig_pdf_innehaller_en_sida_per_anstalld() {
        let lista = vec![
            exempel_besked("Anna Åkerman"),
            exempel_besked("Örjan Äng"),
        ];
        let bytes = alla_lonebesked_pdf(&lista);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/Count 2"));
    }
}
