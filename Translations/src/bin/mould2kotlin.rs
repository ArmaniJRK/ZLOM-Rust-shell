//! mould2kotlin — tłumacz kodu mould -> kotlin (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("mould2kotlin", Language::Mould, Language::Kotlin)
}
