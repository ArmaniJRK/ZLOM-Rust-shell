//! translate — CLI tłumacza kodu (biblioteka: crate `translations`).

use std::io::Read;
use std::process::ExitCode;
use translations::{translate, Language};

const HELP: &str = "\
translate 0.2.0 — tłumacz kodu między Rust, Python, Kotlin, JavaScript, C, C++ i Ruby

Użycie:
  translate --from <język> --to <język> [plik] [-o plik-wyjściowy]
  translate --list
  translate --help
  translate --version

Bez pliku wejściowego czyta ze stdin. Bez -o pisze na stdout.
Język źródłowy można pominąć, gdy plik ma znane rozszerzenie
(.py .rs .kt .js .c .cpp .rb); docelowy domyślnie rust.

Przykłady:
  translate --from python --to rust skrypt.py
  translate --to python program.rs -o program.py
  cat skrypt.rb | translate --from ruby --to rust
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut from: Option<Language> = None;
    let mut to: Option<Language> = None;
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "--version" | "-V" => {
                println!("translate 0.2.0");
                return ExitCode::SUCCESS;
            }
            "--list" | "--languages" => {
                for lang in Language::all() {
                    println!("{} (.{})", lang.name(), lang.extension());
                }
                return ExitCode::SUCCESS;
            }
            "--from" | "-f" => {
                i += 1;
                match args.get(i).and_then(|s| Language::from_name(s)) {
                    Some(lang) => from = Some(lang),
                    None => {
                        eprintln!("translate: nieznany język źródłowy: {}", args.get(i).map(|s| s.as_str()).unwrap_or(""));
                        return ExitCode::from(2);
                    }
                }
            }
            "--to" | "-t" => {
                i += 1;
                match args.get(i).and_then(|s| Language::from_name(s)) {
                    Some(lang) => to = Some(lang),
                    None => {
                        eprintln!("translate: nieznany język docelowy: {}", args.get(i).map(|s| s.as_str()).unwrap_or(""));
                        return ExitCode::from(2);
                    }
                }
            }
            "-o" | "--output" => {
                i += 1;
                output = args.get(i).cloned();
                if output.is_none() {
                    eprintln!("translate: -o wymaga nazwy pliku");
                    return ExitCode::from(2);
                }
            }
            "-" => {}
            other if other.starts_with('-') => {
                eprintln!("translate: nieznana opcja {other} (zobacz --help)");
                return ExitCode::from(2);
            }
            other => input = Some(other.to_string()),
        }
        i += 1;
    }

    let source = match &input {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("translate: nie mogę przeczytać {path}: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => {
            let mut text = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut text) {
                eprintln!("translate: błąd czytania stdin: {e}");
                return ExitCode::FAILURE;
            }
            text
        }
    };

    let from = match from.or_else(|| {
        input
            .as_deref()
            .and_then(|p| p.rsplit('.').next())
            .and_then(Language::from_extension)
    }) {
        Some(lang) => lang,
        None => {
            eprintln!("translate: podaj --from <język> (zobacz --list)");
            return ExitCode::from(2);
        }
    };
    let to = to.unwrap_or(Language::Rust);

    match translate(&source, from, to) {
        Ok(result) => {
            match output {
                Some(path) => {
                    if let Err(e) = std::fs::write(&path, result) {
                        eprintln!("translate: nie mogę zapisać {path}: {e}");
                        return ExitCode::FAILURE;
                    }
                }
                None => print!("{result}"),
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("translate: {from} -> {to}: {e}");
            ExitCode::FAILURE
        }
    }
}
