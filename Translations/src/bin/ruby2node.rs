//! ruby2node — tłumacz kodu ruby -> node (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("ruby2node", Language::Ruby, Language::JavaScript)
}
