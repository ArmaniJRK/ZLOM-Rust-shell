//! node2ruby — tłumacz kodu node -> ruby (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("node2ruby", Language::JavaScript, Language::Ruby)
}
