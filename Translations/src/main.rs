//! translate — CLI tłumacza kodu (biblioteka: crate `translations`).
//!
//! Wejście/wyjście idzie przez bezpieczne helpery z `translations::cli`
//! (limit rozmiaru, zwykły plik, `-o` bez podążania za symlinkiem,
//! argumenty spoza UTF-8 bez paniki) — patrz `docs/audit.md`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use translations::cli::{
    err_line, read_source, run_translated, write_output, write_stdout, VERSION,
};
use translations::{translate, Language};

fn help() -> String {
    format!(
        "\
translate {VERSION} — tłumacz kodu między Rust, Python, Kotlin, JavaScript, C, C++ i Ruby

Użycie:
  translate --from <język> --to <język> [plik] [-o plik-wyjściowy]
  translate --from <język> --to <język> [plik] --run [-- argumenty...]
  translate --list
  translate --help
  translate --version

Bez pliku wejściowego (albo z -) czyta ze stdin. Bez -o (albo z -o -)
pisze na stdout. --run tłumaczy i uruchamia wynik w języku docelowym.
Język źródłowy można pominąć, gdy plik ma znane rozszerzenie
(.py .rs .kt .js .c .cpp .rb .mould); docelowy domyślnie rust.
Po -- następny argument jest plikiem, nawet gdy zaczyna się od -
(z --run: argumentami uruchamianego programu).

Przykłady:
  translate --from python --to rust skrypt.py
  translate --to python program.rs -o program.py
  cat skrypt.rb | translate --from ruby --to rust
  echo 'print(40 + 2)' | translate --from python --to rust --run
"
    )
}

fn main() -> ExitCode {
    // args_os, nie args: nie-UTF8 nazwa pliku nie może panikować.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    {
        let text_args: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        translations::swapsrv_autostart::ensure_for_args(&text_args, "translate");
    }
    let mut from: Option<Language> = None;
    let mut to: Option<Language> = None;
    let mut input: Option<PathBuf> = None;
    let mut seen_input = false;
    let mut output: Option<PathBuf> = None;
    let mut seen_output = false;
    let mut run = false;
    let mut run_args: Vec<OsString> = Vec::new();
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
            Some("--run") => run = true,
            Some("-o" | "--output") => {
                i += 1;
                match args.get(i) {
                    // `-o -` to stdout (konwencja), nie plik o nazwie "-".
                    Some(path) => {
                        seen_output = true;
                        output = (path.to_str() != Some("-")).then(|| PathBuf::from(path));
                    }
                    None => {
                        err_line("translate: -o wymaga nazwy pliku");
                        return ExitCode::from(2);
                    }
                }
            }
            Some("--") => {
                if run {
                    run_args.extend_from_slice(&args[i + 1..]);
                    break;
                }
                only_positional = true;
            }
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
                // `-` znaczy stdin także po `--` (wcześniej próbował
                // otworzyć plik o nazwie "-").
                if args[i].to_str() != Some("-") {
                    input = Some(PathBuf::from(&args[i]));
                }
            }
        }
        i += 1;
    }
    if run && seen_output {
        err_line("translate: --run i -o wykluczają się");
        return ExitCode::from(2);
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

    // MOULD z pliku: import/use rozwiązuje względem katalogu pliku
    // (jak programy język2język; ze stdin względem bieżącego katalogu).
    let translated = match (from, &input) {
        (Language::Mould, Some(path)) => {
            let base = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            translations::translate_mould_at(&source, &base, to)
        }
        _ => translate(&source, from, to),
    };
    match translated {
        Ok(result) if run => run_translated("translate", to, &result, &run_args),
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
