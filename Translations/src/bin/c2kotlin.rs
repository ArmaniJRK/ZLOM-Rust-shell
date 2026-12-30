//! c2kotlin — tłumacz kodu c -> kotlin (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("c2kotlin", Language::C, Language::Kotlin)
}
