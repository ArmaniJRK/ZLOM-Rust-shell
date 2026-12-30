//! cpp2py — tłumacz kodu cpp -> py (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("cpp2py", Language::Cpp, Language::Python)
}
