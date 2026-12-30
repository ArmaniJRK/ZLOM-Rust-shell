//! Wspólny CLI programów język2język (`py2rust`, `rust2py`, ...).
//!
//! Każdy program z `src/bin/` to cienka nakładka wołająca [`run_pair`]
//! z ustaloną parą języków. Zachowanie jest identyczne dla wszystkich:
//!
//! ```text
//! py2rust [plik] [-o wyjście] [--run [-- argumenty...]]
//! ```
//!
//! Bez pliku (albo z `-`) czyta stdin, bez `-o` pisze na stdout.
//! `--run` tłumaczy i od razu uruchamia wynik: Rust przez `rustc`,
//! Python przez `python3`, JavaScript przez `node`, Ruby przez `ruby`,
//! C przez `cc`, C++ przez `c++`. Dla Kotlina `--run` zwraca jasny
//! błąd (brak zakładanego `kotlinc` w środowisku).
//! Kody wyjścia: 0 ok, 1 błąd tłumaczenia/uruchomienia, 2 błąd użycia.

use crate::{translate, Language};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Krótka nazwa języka używana w nazwach programów (py, node, ...).
pub fn short_name(lang: Language) -> &'static str {
    match lang {
        Language::Rust => "rust",
        Language::Python => "py",
        Language::Kotlin => "kotlin",
        Language::JavaScript => "node",
        Language::C => "c",
        Language::Cpp => "cpp",
        Language::Ruby => "ruby",
    }
}

fn help(name: &str, from: Language, to: Language) -> String {
    format!(
        "\
{name} {VERSION} — tłumacz kodu {from} -> {to}

Użycie:
  {name} [plik] [-o plik-wyjściowy]
  {name} [plik] --run [-- argumenty-programu...]
  {name} --help
  {name} --version

Bez pliku wejściowego (albo z -) czyta ze stdin. Bez -o pisze na stdout.
--run tłumaczy i uruchamia wynik w języku docelowym ({to}).
Kody wyjścia: 0 ok, 1 błąd tłumaczenia/uruchomienia, 2 błąd użycia.

Przykład:
  {name} program.{} -o program.{}
  cat program.{} | {name}
",
        from.extension(),
        to.extension(),
        from.extension()
    )
}

/// Punkt wejścia programów język2język.
pub fn run_pair(name: &str, from: Language, to: Language) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_pair_args(name, from, to, &args)
}

pub fn run_pair_args(name: &str, from: Language, to: Language, args: &[String]) -> ExitCode {
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;
    let mut run = false;
    let mut run_args: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                print!("{}", help(name, from, to));
                return ExitCode::SUCCESS;
            }
            "--version" | "-V" => {
                println!("{name} {VERSION}");
                return ExitCode::SUCCESS;
            }
            "--run" => run = true,
            "--" => {
                run_args.extend_from_slice(&args[i + 1..]);
                break;
            }
            "-o" | "--output" => {
                i += 1;
                match args.get(i) {
                    Some(path) => output = Some(path.clone()),
                    None => {
                        eprintln!("{name}: -o wymaga nazwy pliku");
                        return ExitCode::from(2);
                    }
                }
            }
            "-" => {}
            other if other.starts_with('-') => {
                eprintln!("{name}: nieznana opcja {other} (zobacz --help)");
                return ExitCode::from(2);
            }
            other => {
                if input.is_some() {
                    eprintln!("{name}: za dużo plików wejściowych (zobacz --help)");
                    return ExitCode::from(2);
                }
                input = Some(other.to_string());
            }
        }
        i += 1;
    }
    if run && output.is_some() {
        eprintln!("{name}: --run i -o wykluczają się");
        return ExitCode::from(2);
    }

    let source = match &input {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) => {
                eprintln!("{name}: nie mogę przeczytać {path}: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => {
            let mut text = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut text) {
                eprintln!("{name}: błąd czytania stdin: {e}");
                return ExitCode::FAILURE;
            }
            text
        }
    };

    let result = match translate(&source, from, to) {
        Ok(result) => result,
        Err(e) => {
            eprintln!("{name}: {from} -> {to}: {e}");
            return ExitCode::FAILURE;
        }
    };

    if run {
        return run_translated(name, to, &result, &run_args);
    }
    match output {
        Some(path) => match std::fs::write(&path, result) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{name}: nie mogę zapisać {path}: {e}");
                ExitCode::FAILURE
            }
        },
        None => {
            print!("{result}");
            ExitCode::SUCCESS
        }
    }
}

/// Prywatny katalog tymczasowy 0700 (jak w builtin `translate --run`).
fn private_temp_dir() -> std::io::Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "translations-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

fn run_command(name: &str, program: &str, args: &[String]) -> i32 {
    match Command::new(program).args(args).status() {
        Ok(status) => status.code().unwrap_or(1).clamp(0, 255),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("{name}: --run wymaga programu {program}, którego nie ma w PATH");
            1
        }
        Err(e) => {
            eprintln!("{name}: nie mogę uruchomić {program}: {e}");
            1
        }
    }
}

/// Tłumaczenie już wykonane; uruchamia wynik w języku docelowym.
fn run_translated(name: &str, to: Language, code: &str, run_args: &[String]) -> ExitCode {
    if to == Language::Kotlin {
        eprintln!(
            "{name}: --run dla Kotlina nie jest obsługiwane (brak zakładanego kotlinc); \
             przetłumacz do pliku i skompiluj ręcznie"
        );
        return ExitCode::FAILURE;
    }
    let dir = match private_temp_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("{name}: nie mogę utworzyć katalogu tymczasowego: {e}");
            return ExitCode::FAILURE;
        }
    };
    let code_path = dir.join(format!("program.{}", to.extension()));
    if let Err(e) = std::fs::write(&code_path, code) {
        eprintln!("{name}: nie mogę zapisać {}: {e}", code_path.display());
        let _ = std::fs::remove_dir_all(&dir);
        return ExitCode::FAILURE;
    }
    let code_str = code_path.to_string_lossy().into_owned();
    let exit = match to {
        Language::Python => run_command(name, "python3", &with_args(&code_str, run_args)),
        Language::JavaScript => run_command(name, "node", &with_args(&code_str, run_args)),
        Language::Ruby => run_command(name, "ruby", &with_args(&code_str, run_args)),
        Language::Rust | Language::C | Language::Cpp => {
            let compiler = match to {
                Language::Rust => "rustc",
                Language::C => "cc",
                _ => "c++",
            };
            let bin = dir.join("program");
            let bin_str = bin.to_string_lossy().into_owned();
            let compiled = run_command(
                name,
                compiler,
                &[code_str.clone(), "-o".to_string(), bin_str.clone()],
            );
            if compiled == 0 {
                run_command(name, &bin_str, run_args)
            } else {
                compiled
            }
        }
        Language::Kotlin => unreachable!("kotlin handled above"),
    };
    let _ = std::fs::remove_dir_all(&dir);
    ExitCode::from(exit.clamp(0, 255) as u8)
}

fn with_args(file: &str, args: &[String]) -> Vec<String> {
    let mut all = vec![file.to_string()];
    all.extend_from_slice(args);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_match_program_names() {
        assert_eq!(short_name(Language::Python), "py");
        assert_eq!(short_name(Language::JavaScript), "node");
        assert_eq!(short_name(Language::Rust), "rust");
        assert_eq!(short_name(Language::Cpp), "cpp");
    }

    #[test]
    fn help_shows_direction() {
        let text = help("py2rust", Language::Python, Language::Rust);
        assert!(text.contains("python -> rust"), "{text}");
        assert!(text.contains("py2rust program.py"), "{text}");
    }
}
