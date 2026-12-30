//! kotlin2mould — tłumacz kodu kotlin -> mould (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("kotlin2mould", Language::Kotlin, Language::Mould)
}
