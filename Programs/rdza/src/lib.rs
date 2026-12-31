//! Biblioteka RDZA/COLA: format .rdza, deskryptor backendu COLA,
//! automatyczne tłumaczenie na Rust i logika programu `cola`.
//! Binarki `rdza` i `cola` korzystają z tych modułów; `cola` jest
//! samodzielnym programem (`cola <akcja>`), nie podkomendą rdza.

pub mod android_tools;
pub mod auto_translate;
pub mod autopsy;
pub mod cola;
pub mod crates;
pub mod descriptor;
pub mod ffi;
pub mod format;
pub mod image;
pub mod meth;
pub mod module_registry;
pub mod mould_core;
pub mod native;
pub mod platform;
pub mod release;
pub mod repositories;
pub mod sandbox;
pub mod swapsrv_autostart;
pub mod watch;

/// Katalog domowy: HOME (Unix/Termux), a na Windows USERPROFILE
/// (HOME zwykle nie istnieje). None, gdy żaden nie jest ustawiony.
pub fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
}
