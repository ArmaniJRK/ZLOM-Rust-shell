//! ruby2py — tłumacz kodu ruby -> py (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("ruby2py", Language::Ruby, Language::Python)
}
