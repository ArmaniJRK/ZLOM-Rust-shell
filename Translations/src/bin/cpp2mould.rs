//! cpp2mould — tłumacz kodu cpp -> mould (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("cpp2mould", Language::Cpp, Language::Mould)
}
