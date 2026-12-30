//! kotlin2rust — tłumacz kodu kotlin -> rust (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("kotlin2rust", Language::Kotlin, Language::Rust)
}
