//! ruby2kotlin — tłumacz kodu ruby -> kotlin (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("ruby2kotlin", Language::Ruby, Language::Kotlin)
}
