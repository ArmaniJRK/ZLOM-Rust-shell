//! c2node — tłumacz kodu c -> node (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("c2node", Language::C, Language::JavaScript)
}
