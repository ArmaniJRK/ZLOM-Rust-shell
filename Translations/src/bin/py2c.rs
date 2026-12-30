//! py2c — tłumacz kodu py -> c (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("py2c", Language::Python, Language::C)
}
