//! Grundbok pluginprotokoll 1: uppstart via stdin, avslut vid EOF och proxy-headers.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use tokio::sync::{oneshot, watch};

/// Protokollversion som pluginet implementerar.
pub const PROTOKOLL_VERSION: u32 = 1;

/// Startkonfiguration som Grundbok skriver som en JSON-rad på standard in.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StartKonfig {
    pub protokoll: u32,
    pub token: String,
    pub hemlighet: String,
    pub grundbok_url: String,
    pub data_dir: PathBuf,
}

impl StartKonfig {
    /// Tolkar och validerar en JSON-rad från Grundbok.
    pub fn tolka_rad(rad: &str) -> Result<Self> {
        let ren = rad.trim();
        if ren.is_empty() {
            bail!("Tom startkonfiguration på standard in");
        }
        let konfig: Self =
            serde_json::from_str(ren).context("Ogiltig JSON i startkonfiguration på standard in")?;
        konfig.validera()?;
        Ok(konfig)
    }

    pub fn validera(&self) -> Result<()> {
        if self.protokoll != PROTOKOLL_VERSION {
            bail!(
                "Stöder bara protokoll {PROTOKOLL_VERSION}, fick {}",
                self.protokoll
            );
        }
        if self.token.trim().is_empty() {
            bail!("Saknar token i startkonfigurationen");
        }
        if self.hemlighet.trim().is_empty() {
            bail!("Saknar hemlighet i startkonfigurationen");
        }
        if self.grundbok_url.trim().is_empty() {
            bail!("Saknar grundbok_url i startkonfigurationen");
        }
        if self.data_dir.as_os_str().is_empty() {
            bail!("Saknar data_dir i startkonfigurationen");
        }
        Ok(())
    }
}

/// Kontext från Grundboks proxy-headers på ett inkommande HTTP-anrop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnropKontext {
    pub foretag_id: Option<i64>,
    pub anvandare_id: Option<i64>,
    pub anvandarnamn: Option<String>,
    pub ratter: Vec<String>,
    pub biljett: Option<String>,
    pub bas_sokvag: String,
}

impl AnropKontext {
    /// Läser ut Grundboks proxy-headers från ett HTTP-anrop.
    pub fn fran_headers(headers: &HeaderMap) -> Self {
        let header_str = |namn: &str| -> Option<String> {
            headers
                .get(namn)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };

        let foretag_id = header_str("x-grundbok-company-id").and_then(|s| s.parse::<i64>().ok());
        let anvandare_id = header_str("x-grundbok-user-id").and_then(|s| s.parse::<i64>().ok());
        let anvandarnamn = header_str("x-grundbok-user-name");
        let ratter = header_str("x-grundbok-user-rights")
            .map(|s| {
                s.split(',')
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let biljett = header_str("x-grundbok-ticket");
        let bas_sokvag = header_str("x-grundbok-base-path").unwrap_or_default();

        Self {
            foretag_id,
            anvandare_id,
            anvandarnamn,
            ratter,
            biljett,
            bas_sokvag,
        }
    }

    /// Returnerar `true` om användaren har skrivrättighet (`skriv`).
    pub fn har_skrivratt(&self) -> bool {
        self.ratter.iter().any(|r| r == "skriv")
    }
}

/// Jämför den delade hemligheten i konstant tid.
pub fn hemlighet_stammer(forvantad: &str, mottagen: &str) -> bool {
    !forvantad.is_empty() && bool::from(forvantad.as_bytes().ct_eq(mottagen.as_bytes()))
}

/// Läser första JSON-raden från `stdin` och övervakar sedan `stdin` i en bakgrundstråd.
/// När `stdin` stängs (EOF) skickas `true` på den returnerade `watch::Receiver`.
pub async fn starta_stdin_lasare() -> Result<(StartKonfig, watch::Receiver<bool>)> {
    let lasare = BufReader::new(std::io::stdin());
    starta_lasare(lasare).await
}

/// Generisk version av `starta_stdin_lasare` för testning med valfri `BufRead`.
pub async fn starta_lasare<R: BufRead + Send + 'static>(
    mut lasare: R,
) -> Result<(StartKonfig, watch::Receiver<bool>)> {
    let (konfig_tx, konfig_rx) = oneshot::channel::<Result<StartKonfig>>();
    let (avsluta_tx, avsluta_rx) = watch::channel(false);

    std::thread::Builder::new()
        .name("stdin-overvakare".into())
        .spawn(move || {
            let mut forsta_rad = String::new();
            let resultat = match lasare.read_line(&mut forsta_rad) {
                Ok(0) => Err(anyhow::anyhow!(
                    "Standard in stängdes innan startkonfigurationen lästes"
                )),
                Ok(_) => StartKonfig::tolka_rad(&forsta_rad),
                Err(e) => Err(anyhow::anyhow!("Kunde inte läsa standard in: {e}")),
            };

            let ok = resultat.is_ok();
            let _ = konfig_tx.send(resultat);
            if !ok {
                let _ = avsluta_tx.send(true);
                return;
            }

            // Håll stdin öppet och vänta på EOF (eller läsfel) som signal för avslut.
            let mut skrap = String::new();
            loop {
                skrap.clear();
                match lasare.read_line(&mut skrap) {
                    Ok(0) | Err(_) => {
                        let _ = avsluta_tx.send(true);
                        break;
                    }
                    Ok(_) => {}
                }
            }
        })
        .context("Kunde inte starta tråd för att övervaka standard in")?;

    let konfig = konfig_rx
        .await
        .context("Övervakningstråden för standard in avslutades oväntat")??;
    Ok((konfig, avsluta_rx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn tolkar_giltig_startkonfig() {
        let json = r#"{"protokoll":1,"token":"gb_plg_abc","hemlighet":"hemlig123","grundbok_url":"http://127.0.0.1:8100","data_dir":"/tmp/lon/data"}"#;
        let k = StartKonfig::tolka_rad(json).unwrap();
        assert_eq!(k.protokoll, 1);
        assert_eq!(k.token, "gb_plg_abc");
        assert_eq!(k.hemlighet, "hemlig123");
        assert_eq!(k.grundbok_url, "http://127.0.0.1:8100");
        assert_eq!(k.data_dir, PathBuf::from("/tmp/lon/data"));
    }

    #[test]
    fn nekar_fel_protokoll_och_tomma_falt() {
        let fel_protokoll = r#"{"protokoll":2,"token":"t","hemlighet":"h","grundbok_url":"http://127.0.0.1:8100","data_dir":"/tmp"}"#;
        assert!(StartKonfig::tolka_rad(fel_protokoll).is_err());

        let tom_hemlighet = r#"{"protokoll":1,"token":"t","hemlighet":"","grundbok_url":"http://127.0.0.1:8100","data_dir":"/tmp"}"#;
        assert!(StartKonfig::tolka_rad(tom_hemlighet).is_err());
    }

    #[test]
    fn hemlighet_jamfors_korrekt() {
        assert!(hemlighet_stammer("abc123", "abc123"));
        assert!(!hemlighet_stammer("abc123", "abc124"));
        assert!(!hemlighet_stammer("abc123", ""));
        assert!(!hemlighet_stammer("", ""));
    }

    #[tokio::test]
    async fn avslutas_nar_stdin_stangs() {
        let indata = "{\"protokoll\":1,\"token\":\"t\",\"hemlighet\":\"h\",\"grundbok_url\":\"http://127.0.0.1:8100\",\"data_dir\":\"/tmp\"}\n";
        let (konfig, mut avsluta_rx) = starta_lasare(Cursor::new(indata.as_bytes())).await.unwrap();
        assert_eq!(konfig.token, "t");
        avsluta_rx.wait_for(|&v| v).await.unwrap();
    }
}
