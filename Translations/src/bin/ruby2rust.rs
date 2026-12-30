//! ruby2rust — tłumacz kodu ruby -> rust (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("ruby2rust", Language::Ruby, Language::Rust)
}
