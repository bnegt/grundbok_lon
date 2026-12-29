//! Grundbok Lön – fristående plugin för löner till flera anställda (Grundbok protokoll 1).

pub mod agi;
pub mod agi_xml;
pub mod anstalld;
pub mod avgift;
pub mod bokforing;
pub mod db;
pub mod forman;
pub mod lonekorning;
pub mod pdf;
pub mod personnummer;
pub mod protokoll;
pub mod semester;
pub mod sjuklon;
pub mod skattetabell;
pub mod timlon;
pub mod webb;

use std::sync::Arc;

use db::Db;
use protokoll::StartKonfig;

/// Delat applikationstillstånd för HTTP-servern.
#[derive(Clone)]
pub struct AppTillstand {
    pub konfig: Arc<StartKonfig>,
    pub db: Db,
}

impl AppTillstand {
    pub fn ny(konfig: StartKonfig, db: Db) -> Self {
        Self {
            konfig: Arc::new(konfig),
            db,
        }
    }
}
