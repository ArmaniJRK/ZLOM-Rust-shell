//! rust2c — tłumacz kodu rust -> c (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("rust2c", Language::Rust, Language::C)
}
