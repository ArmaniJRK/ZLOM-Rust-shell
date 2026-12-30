//! c2py — tłumacz kodu c -> py (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("c2py", Language::C, Language::Python)
}
