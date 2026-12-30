//! rust2cpp — tłumacz kodu rust -> cpp (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("rust2cpp", Language::Rust, Language::Cpp)
}
