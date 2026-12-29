//! Egen SQLite-databas i pluginets datakatalog med versionerade migreringar.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use rusqlite::Connection;

/// Filnamn för pluginets databas i `data_dir`.
pub const DATABAS_FILNAMN: &str = "grundbok_lon.db";

/// Versionerade SQL-migreringar som körs i stigande ordning.
const MIGRERINGAR: &[(i64, &str, &str)] = &[
    (1, "0001_init", include_str!("../migrations/0001_init.sql")),
    (
        2,
        "0002_anstallda",
        include_str!("../migrations/0002_anstallda.sql"),
    ),
    (
        3,
        "0003_lonekorningar",
        include_str!("../migrations/0003_lonekorningar.sql"),
    ),
    (
        4,
        "0004_semester",
        include_str!("../migrations/0004_semester.sql"),
    ),
    (
        5,
        "0005_sjuklon",
        include_str!("../migrations/0005_sjuklon.sql"),
    ),
    (
        6,
        "0006_timlon",
        include_str!("../migrations/0006_timlon.sql"),
    ),
    (
        7,
        "0007_formaner",
        include_str!("../migrations/0007_formaner.sql"),
    ),
    (
        8,
        "0008_skattetabeller",
        include_str!("../migrations/0008_skattetabeller.sql"),
    ),
];

/// Trådsäker handtag till pluginets SQLite-databas.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    sokvag: PathBuf,
}

impl Db {
    /// Skapar `data_dir` vid behov, öppnar `<data_dir>/grundbok_lon.db` och kör alla migreringar.
    pub fn oppna_i_katalog(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("Kunde inte skapa datakatalog {}", data_dir.display()))?;
        let sokvag = data_dir.join(DATABAS_FILNAMN);
        Self::oppna(&sokvag)
    }

    /// Öppnar en SQLite-databas på angiven sökväg och kör alla oapplicerade migreringar.
    pub fn oppna(sokvag: &Path) -> Result<Self> {
        let mut conn = Connection::open(sokvag)
            .with_context(|| format!("Kunde inte öppna databasen {}", sokvag.display()))?;
        konfigurera_anslutning(&conn)?;
        kor_migreringar(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            sokvag: sokvag.to_path_buf(),
        })
    }

    /// Öppnar en tillfällig databas i minnet (för tester).
    #[cfg(test)]
    pub fn i_minnet() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        konfigurera_anslutning(&conn)?;
        kor_migreringar(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            sokvag: PathBuf::from(":memory:"),
        })
    }

    /// Sökvägen till databasfilen.
    pub fn sokvag(&self) -> &Path {
        &self.sokvag
    }

    /// Kör en funktion med låst databasanslutning.
    pub(crate) fn med_anslutning<T, E>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<crate::anstalld::AnstalldFel>,
    {
        let conn = self.conn.lock().map_err(|_| {
            E::from(crate::anstalld::AnstalldFel::Databas(
                "Databaslåset är förgiftat".into(),
            ))
        })?;
        f(&conn)
    }

    /// Kör en funktion med muterbar låst databasanslutning (t.ex. för transaktioner).
    pub(crate) fn med_anslutning_mut<T, E>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<crate::anstalld::AnstalldFel>,
    {
        let mut conn = self.conn.lock().map_err(|_| {
            E::from(crate::anstalld::AnstalldFel::Databas(
                "Databaslåset är förgiftat".into(),
            ))
        })?;
        f(&mut conn)
    }

    /// Returnerar högsta applicerade migreringsversionen (0 om inga körts).
    pub fn schema_version(&self) -> Result<i64> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("Databaslåset är förgiftat"))?;
        let version: i64 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migreringar",
            [],
            |rad| rad.get(0),
        )?;
        Ok(version)
    }
}

fn konfigurera_anslutning(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .context("Kunde inte konfigurera SQLite-anslutningen")?;
    Ok(())
}

fn kor_migreringar(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migreringar (
            version INTEGER PRIMARY KEY,
            namn TEXT NOT NULL,
            kord_vid TEXT NOT NULL DEFAULT (datetime('now'))
        );",
    )
    .context("Kunde inte skapa tabellen schema_migreringar")?;

    let nuvarande: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migreringar",
        [],
        |rad| rad.get(0),
    )?;

    for &(version, namn, sql) in MIGRERINGAR {
        if version <= nuvarande {
            continue;
        }
        let tx = conn.transaction().with_context(|| {
            format!("Kunde inte starta transaktion för migrering {version} ({namn})")
        })?;
        tx.execute_batch(sql)
            .with_context(|| format!("Migrering {version} ({namn}) misslyckades"))?;
        tx.execute(
            "INSERT INTO schema_migreringar (version, namn) VALUES (?1, ?2)",
            rusqlite::params![version, namn],
        )?;
        tx.commit().with_context(|| {
            format!("Kunde inte spara migrering {version} ({namn})")
        })?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn skapar_databas_och_kor_migreringar_idempotent() {
        let dir = tempdir().unwrap();
        let db1 = Db::oppna_i_katalog(dir.path()).unwrap();
        assert!(dir.path().join(DATABAS_FILNAMN).exists());
        assert_eq!(db1.schema_version().unwrap(), 8);
        drop(db1);

        // Att öppna igen ska vara helt idempotent.
        let db2 = Db::oppna_i_katalog(dir.path()).unwrap();
        assert_eq!(db2.schema_version().unwrap(), 8);
    }

    #[test]
    fn i_minnet_fungerar() {
        let db = Db::i_minnet().unwrap();
        assert_eq!(db.schema_version().unwrap(), 8);
    }
}
