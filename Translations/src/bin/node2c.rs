//! node2c — tłumacz kodu node -> c (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("node2c", Language::JavaScript, Language::C)
}
