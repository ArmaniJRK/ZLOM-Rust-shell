//! Własny format konfiguracji .rdza (kopia modułu format z RDZA).
//!
//! ```text
//! server {
//!     bind = "127.0.0.1:7421"
//!     root = "modules"
//!     upload = false
//! }
//! ```

pub mod lexer;
pub mod parser;
pub mod serialize;

pub use parser::{parse, Assignment, Block, Document, Value};
pub use serialize::serialize;
