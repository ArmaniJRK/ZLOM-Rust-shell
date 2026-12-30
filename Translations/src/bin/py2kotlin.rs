//! py2kotlin — tłumacz kodu py -> kotlin (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("py2kotlin", Language::Python, Language::Kotlin)
}
