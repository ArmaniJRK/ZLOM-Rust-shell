//! cpp2node — tłumacz kodu cpp -> node (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("cpp2node", Language::Cpp, Language::JavaScript)
}
