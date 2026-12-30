//! node2mould — tłumacz kodu node -> mould (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("node2mould", Language::JavaScript, Language::Mould)
}
