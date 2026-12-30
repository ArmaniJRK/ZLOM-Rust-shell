//! rust2ruby — tłumacz kodu rust -> ruby (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("rust2ruby", Language::Rust, Language::Ruby)
}
