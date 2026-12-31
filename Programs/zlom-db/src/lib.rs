//! ZLOM-DB — lokalna baza danych środowiska ZLOM.
//!
//! Rdzeń Rust: key-value + tabele/kolekcje w przestrzeniach nazw
//! aplikacji, config globalny i przestrzeni, rejestr usług, historia
//! operacji; plik `~/.zlom-db/db.rdza` (koperta JSON, format własny),
//! blokada pliku, zapisy atomowe 0600, transakcje z rollbackiem,
//! backup/eksport/import JSON.
//!
//! Rdzeń MOULD obok (`mould_core`, jak w SWAPSRV): parser/kompilator
//! języka MOULD + Translations, komenda `zlom-db mould check|info|emit|run`.

pub mod db;
pub mod json;
pub mod mould_core;
pub mod swapsrv_autostart;

pub use db::{
    atomic_write, default_path, format_fields, lock_path_for, now_secs, read_capped, valid_name,
    Db, FileLock, HistoryEntry, Namespace, Record, Result, Service, Store, DEFAULT_NS, FORMAT,
    FORMAT_VERSION,
};
pub use json::Value;
