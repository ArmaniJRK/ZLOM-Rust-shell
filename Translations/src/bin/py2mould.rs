//! py2mould — tłumacz kodu py -> mould (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("py2mould", Language::Python, Language::Mould)
}
