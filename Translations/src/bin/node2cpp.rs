//! node2cpp — tłumacz kodu node -> cpp (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("node2cpp", Language::JavaScript, Language::Cpp)
}
