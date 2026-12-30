//! cpp2c — tłumacz kodu cpp -> c (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("cpp2c", Language::Cpp, Language::C)
}
