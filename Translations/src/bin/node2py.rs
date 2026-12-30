//! node2py — tłumacz kodu node -> py (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("node2py", Language::JavaScript, Language::Python)
}
