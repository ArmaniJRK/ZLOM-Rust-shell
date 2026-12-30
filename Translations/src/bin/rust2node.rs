//! rust2node — tłumacz kodu rust -> node (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("rust2node", Language::Rust, Language::JavaScript)
}
