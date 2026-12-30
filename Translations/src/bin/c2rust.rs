//! c2rust — tłumacz kodu c -> rust (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("c2rust", Language::C, Language::Rust)
}
