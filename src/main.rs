use std::io::Write;

use anyhow::{Context, Result};
use grundbok_lon::db::Db;
use grundbok_lon::protokoll::starta_stdin_lasare;
use grundbok_lon::webb::bygg_router;
use grundbok_lon::AppTillstand;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    // Logga alltid till stderr – stdout rad 1 är reserverad för portnumret till Grundbok.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let (konfig, mut avsluta_rx) = starta_stdin_lasare().await?;
    let db = Db::oppna_i_katalog(&konfig.data_dir)?;

    let lyssnare = TcpListener::bind(("127.0.0.1", 0))
        .await
        .context("Kunde inte binda till en ledig lokal port")?;
    let port = lyssnare
        .local_addr()
        .context("Kunde inte läsa lokal adress")?
        .port();

    let app = bygg_router(AppTillstand::ny(konfig, db));

    // Skriv portnumret på stdout och spola direkt så Grundbok vet att servern lyssnar.
    {
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "{{\"port\":{port}}}")?;
        stdout.flush()?;
    }

    axum::serve(lyssnare, app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = avsluta_rx.wait_for(|&v| v) => {
                    tracing::info!("Standard in stängdes, avslutar grundbok-lon");
                }
                _ = tokio::signal::ctrl_c() => {
                    tracing::info!("Fick avbrottssignal, avslutar grundbok-lon");
                }
            }
        })
        .await
        .context("HTTP-servern avslutades med fel")?;

    Ok(())
}
