//! Własny format konfiguracji — skopiowany i zaadaptowany z RDZA/COLA
//! (tam zastępuje TOML w manifestach i configu COLA; tu służy plikowi
//! `~/.zlom/config.rdza`, patrz `crate::config`).
//!
//! Składnia:
//!
//! ```text
//! shell {
//!     theme = "color"
//!     history_size = 1000
//!     suggest = true
//! }
//!
//! alias {
//!     ll = "ls -la"
//! }
//! ```
//!
//! Bloki mogą się zagnieżdżać. Wartości: string, liczba, bool,
//! identyfikator (gołe słowo) i lista. Komentarze: `#` oraz `//`.
//! Zero zależności — sam `std`, jak reszta ZLOM-a.

#[allow(dead_code)]
pub mod lexer;
// API zachowane w całości z RDZA/COLA; część (np. Block::set,
// serialize) nie ma jeszcze użytkownika w ZLOM-ie.
#[allow(dead_code)]
pub mod parser;
#[allow(dead_code)]
pub mod serialize;

#[allow(unused_imports)]
pub use parser::{parse, Assignment, Block, Document, Value};
#[allow(unused_imports)]
pub use serialize::serialize;
