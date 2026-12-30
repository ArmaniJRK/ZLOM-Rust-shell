//! kotlin2c — tłumacz kodu kotlin -> c (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("kotlin2c", Language::Kotlin, Language::C)
}
