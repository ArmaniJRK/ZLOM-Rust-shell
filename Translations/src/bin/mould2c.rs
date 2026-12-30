//! mould2c — tłumacz kodu mould -> c (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("mould2c", Language::Mould, Language::C)
}
