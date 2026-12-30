//! kotlin2cpp — tłumacz kodu kotlin -> cpp (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("kotlin2cpp", Language::Kotlin, Language::Cpp)
}
