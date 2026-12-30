//! c2cpp — tłumacz kodu c -> cpp (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("c2cpp", Language::C, Language::Cpp)
}
