//! cpp2rust — tłumacz kodu cpp -> rust (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("cpp2rust", Language::Cpp, Language::Rust)
}
