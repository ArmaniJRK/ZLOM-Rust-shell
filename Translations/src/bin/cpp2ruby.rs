//! cpp2ruby — tłumacz kodu cpp -> ruby (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("cpp2ruby", Language::Cpp, Language::Ruby)
}
