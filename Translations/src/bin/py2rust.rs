//! py2rust — tłumacz kodu py -> rust (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("py2rust", Language::Python, Language::Rust)
}
