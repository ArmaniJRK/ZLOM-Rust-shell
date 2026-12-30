//! ruby2mould — tłumacz kodu ruby -> mould (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("ruby2mould", Language::Ruby, Language::Mould)
}
