//! rust2mould — tłumacz kodu rust -> mould (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("rust2mould", Language::Rust, Language::Mould)
}
