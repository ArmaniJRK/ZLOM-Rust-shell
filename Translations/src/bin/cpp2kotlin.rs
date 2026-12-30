//! cpp2kotlin — tłumacz kodu cpp -> kotlin (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("cpp2kotlin", Language::Cpp, Language::Kotlin)
}
