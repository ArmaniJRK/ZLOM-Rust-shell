//! node2rust — tłumacz kodu node -> rust (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("node2rust", Language::JavaScript, Language::Rust)
}
