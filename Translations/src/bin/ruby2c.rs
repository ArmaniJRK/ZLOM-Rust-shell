//! ruby2c — tłumacz kodu ruby -> c (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("ruby2c", Language::Ruby, Language::C)
}
