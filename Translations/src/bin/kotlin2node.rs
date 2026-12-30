//! kotlin2node — tłumacz kodu kotlin -> node (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("kotlin2node", Language::Kotlin, Language::JavaScript)
}
