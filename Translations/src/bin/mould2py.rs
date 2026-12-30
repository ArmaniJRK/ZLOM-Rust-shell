//! mould2py — tłumacz kodu mould -> py (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("mould2py", Language::Mould, Language::Python)
}
