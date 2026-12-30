//! translate — CLI tłumacza kodu (biblioteka: crate `translations`).
//!
//! Wejście/wyjście idzie przez bezpieczne helpery z `translations::cli`
//! (limit rozmiaru, zwykły plik, `-o` bez podążania za symlinkiem,
//! argumenty spoza UTF-8 bez paniki) — patrz `docs/audit.md`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use translations::cli::{err_line, read_source, write_output, write_stdout, VERSION};
use translations::{translate, Language};

fn help() -> String {
    format!(
        "\
translate {VERSION} — tłumacz kodu między Rust, Python, Kotlin, JavaScript, C, C++ i Ruby

Użycie:
  translate --from <język> --to <język> [plik] [-o plik-wyjściowy]
  translate --list
  translate --help
  translate --version

Bez pliku wejściowego czyta ze stdin. Bez -o pisze na stdout.
Język źródłowy można pominąć, gdy plik ma znane rozszerzenie
(.py .rs .kt .js .c .cpp .rb); docelowy domyślnie rust.
Po -- następny argument jest plikiem, nawet gdy zaczyna się od -.

Przykłady:
  translate --from python --to rust skrypt.py
  translate --to python program.rs -o program.py
  cat skrypt.rb | translate --from ruby --to rust
"
    )
}

fn main() -> ExitCode {
    // args_os, nie args: nie-UTF8 nazwa pliku nie może panikować.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut from: Option<Language> = None;
    let mut to: Option<Language> = None;
    let mut input: Option<PathBuf> = None;
    let mut seen_input = false;
    let mut output: Option<PathBuf> = None;
    let mut only_positional = false;
    let mut i = 0;
    while i < args.len() {
        let arg = if only_positional {
            None
        } else {
            args[i].to_str()
        };
        match arg {
            Some("--help" | "-h") => return write_stdout(&help()),
            Some("--version" | "-V") => {
                return write_stdout(&format!("translate {VERSION}\n"));
            }
            Some("--list" | "--languages") => {
                let mut text = String::new();
                for lang in Language::all() {
                    text.push_str(&format!("{} (.{})\n", lang.name(), lang.extension()));
                }
                return write_stdout(&text);
            }
            Some("--from" | "-f") => {
                i += 1;
                match args
                    .get(i)
                    .and_then(|s| s.to_str())
                    .and_then(Language::from_name)
                {
                    Some(lang) => from = Some(lang),
                    None => {
                        err_line(&format!(
                            "translate: nieznany język źródłowy: {}",
                            args.get(i).map(|s| s.to_string_lossy()).unwrap_or_default()
                        ));
                        return ExitCode::from(2);
                    }
                }
            }
            Some("--to" | "-t") => {
                i += 1;
                match args
                    .get(i)
                    .and_then(|s| s.to_str())
                    .and_then(Language::from_name)
                {
                    Some(lang) => to = Some(lang),
                    None => {
                        err_line(&format!(
                            "translate: nieznany język docelowy: {}",
                            args.get(i).map(|s| s.to_string_lossy()).unwrap_or_default()
                        ));
                        return ExitCode::from(2);
                    }
                }
            }
            Some("-o" | "--output") => {
                i += 1;
                match args.get(i) {
                    Some(path) => output = Some(PathBuf::from(path)),
                    None => {
                        err_line("translate: -o wymaga nazwy pliku");
                        return ExitCode::from(2);
                    }
                }
            }
            Some("--") => only_positional = true,
            Some("-") => {
                if seen_input {
                    err_line("translate: za dużo plików wejściowych (zobacz --help)");
                    return ExitCode::from(2);
                }
                seen_input = true;
            }
            _ if !only_positional
                && args[i]
                    .to_str()
                    .is_some_and(|s| s.len() > 1 && s.starts_with('-')) =>
            {
                err_line(&format!(
                    "translate: nieznana opcja {} (zobacz --help)",
                    args[i].to_string_lossy()
                ));
                return ExitCode::from(2);
            }
            _ => {
                if seen_input {
                    err_line("translate: za dużo plików wejściowych (zobacz --help)");
                    return ExitCode::from(2);
                }
                seen_input = true;
                input = Some(PathBuf::from(&args[i]));
            }
        }
        i += 1;
    }

    let source = match read_source(input.as_deref()) {
        Ok(text) => text,
        Err(e) => {
            let where_ = input
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "stdin".to_string());
            err_line(&format!("translate: nie mogę przeczytać {where_}: {e}"));
            return ExitCode::FAILURE;
        }
    };

    let from = match from.or_else(|| {
        input
            .as_deref()
            .and_then(|p| p.extension())
            .and_then(|ext| ext.to_str())
            .and_then(Language::from_extension)
    }) {
        Some(lang) => lang,
        None => {
            err_line("translate: podaj --from <język> (zobacz --list)");
            return ExitCode::from(2);
        }
    };
    let to = to.unwrap_or(Language::Rust);

    match translate(&source, from, to) {
        Ok(result) => match output {
            Some(path) => match write_output(&path, &result) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    err_line(&format!(
                        "translate: nie mogę zapisać {}: {e}",
                        path.display()
                    ));
                    ExitCode::FAILURE
                }
            },
            None => write_stdout(&result),
        },
        Err(e) => {
            err_line(&format!("translate: {from} -> {to}: {e}"));
            ExitCode::FAILURE
        }
    }
}
