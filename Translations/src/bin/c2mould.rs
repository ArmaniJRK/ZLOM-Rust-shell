//! c2mould — tłumacz kodu c -> mould (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("c2mould", Language::C, Language::Mould)
}
