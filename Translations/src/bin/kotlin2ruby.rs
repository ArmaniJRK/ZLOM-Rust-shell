//! kotlin2ruby — tłumacz kodu kotlin -> ruby (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("kotlin2ruby", Language::Kotlin, Language::Ruby)
}
