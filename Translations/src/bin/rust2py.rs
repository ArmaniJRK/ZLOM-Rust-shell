//! rust2py — tłumacz kodu rust -> py (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("rust2py", Language::Rust, Language::Python)
}
