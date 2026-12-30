//! mould2ruby — tłumacz kodu mould -> ruby (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("mould2ruby", Language::Mould, Language::Ruby)
}
