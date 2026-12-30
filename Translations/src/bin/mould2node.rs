//! mould2node — tłumacz kodu mould -> node (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("mould2node", Language::Mould, Language::JavaScript)
}
