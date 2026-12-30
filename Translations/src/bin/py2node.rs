//! py2node — tłumacz kodu py -> node (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("py2node", Language::Python, Language::JavaScript)
}
