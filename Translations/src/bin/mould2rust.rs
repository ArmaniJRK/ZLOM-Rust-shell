//! mould2rust — tłumacz kodu mould -> rust (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("mould2rust", Language::Mould, Language::Rust)
}
