//! c2ruby — tłumacz kodu c -> ruby (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("c2ruby", Language::C, Language::Ruby)
}
