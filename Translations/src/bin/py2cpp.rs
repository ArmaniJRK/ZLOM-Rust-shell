//! py2cpp — tłumacz kodu py -> cpp (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("py2cpp", Language::Python, Language::Cpp)
}
