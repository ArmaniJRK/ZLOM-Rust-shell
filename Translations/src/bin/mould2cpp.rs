//! mould2cpp — tłumacz kodu mould -> cpp (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("mould2cpp", Language::Mould, Language::Cpp)
}
