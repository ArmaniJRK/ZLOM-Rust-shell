//! node2kotlin — tłumacz kodu node -> kotlin (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("node2kotlin", Language::JavaScript, Language::Kotlin)
}
