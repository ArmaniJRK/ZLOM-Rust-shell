//! kotlin2py — tłumacz kodu kotlin -> py (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("kotlin2py", Language::Kotlin, Language::Python)
}
