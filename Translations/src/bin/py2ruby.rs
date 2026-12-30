//! py2ruby — tłumacz kodu py -> ruby (biblioteka: crate `translations`).

use std::process::ExitCode;
use translations::{cli, Language};

fn main() -> ExitCode {
    cli::run_pair("py2ruby", Language::Python, Language::Ruby)
}
