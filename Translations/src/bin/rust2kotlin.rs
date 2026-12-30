//! rust2kotlin — tłumacz kodu rust -> kotlin (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("rust2kotlin", Language::Rust, Language::Kotlin)
}
