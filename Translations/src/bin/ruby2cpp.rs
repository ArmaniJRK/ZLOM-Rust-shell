//! ruby2cpp — tłumacz kodu ruby -> cpp (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("ruby2cpp", Language::Ruby, Language::Cpp)
}
