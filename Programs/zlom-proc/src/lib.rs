//! zlom-proc — menedżer procesów ekosystemu ZLOM.
//!
//! Rdzeń Rust: lista procesów z /proc, drzewo, snapshot top,
//! start/stop/kill z zasadami bezpieczeństwa (nigdy pid 1 ani
//! własny proces, cudze tylko po potwierdzeniu), priorytety
//! nice/renice własnych procesów, usługi użytkownika przez
//! systemctl --user z wykrywaniem menedżera usług i --dry-run.
//!
//! Rdzeń MOULD obok rdzenia Rust: moduł `mould_core` (wzorzec ze
//! SWAPSRV) z wbudowanym źródłem kształtów Proces/Usluga i komendą
//! `mould check|info|emit|run plik.mould`.

pub mod mould_core;
pub mod swapsrv_autostart;
pub mod procfs;
pub mod service;
pub mod sys;
