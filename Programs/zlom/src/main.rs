//! ZLOM — powłoka w stylu bash/sh, w całości napisana w Rust.
//! Zero zależności zewnętrznych: tylko biblioteka standardowa.
//!
//! Tryby: interaktywny REPL, `zlom -c "komenda"`, `zlom skrypt.zlom`.

mod builtins;
mod exec;
mod expand;
mod lexer;
mod parser;
mod shell;

use shell::Shell;
use std::io::{BufRead, IsTerminal, Write};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = real_main(&args);
    std::process::exit(code);
}

fn real_main(args: &[String]) -> i32 {
    match args.first().map(|s| s.as_str()) {
        None => repl(),
        Some("--help") | Some("-h") => {
            print_help();
            0
        }
        Some("--version") | Some("-V") => {
            println!("zlom {VERSION}");
            0
        }
        Some("-c") => match args.get(1) {
            Some(command) => {
                let mut shell = Shell::new(false);
                exec::run_line_expanded(&mut shell, command);
                shell.should_exit.unwrap_or(shell.last_status)
            }
            None => {
                eprintln!("zlom: -c wymaga komendy");
                2
            }
        },
        Some(flag) if flag.starts_with('-') => {
            eprintln!("zlom: nieznana opcja: {flag} (zobacz --help)");
            2
        }
        Some(path) => {
            let mut shell = Shell::new(false);
            match std::fs::read_to_string(path) {
                Ok(content) => {
                    exec::run_script(&mut shell, &content);
                    shell.should_exit.unwrap_or(shell.last_status)
                }
                Err(e) => {
                    eprintln!("zlom: {path}: {e}");
                    127
                }
            }
        }
    }
}

fn print_help() {
    println!("zlom {VERSION} — powłoka w stylu bash/sh, w całości w Rust");
    println!();
    println!("Użycie:");
    println!("  zlom                  tryb interaktywny (REPL)");
    println!("  zlom -c \"komenda\"     wykonaj jedną komendę");
    println!("  zlom skrypt.zlom      wykonaj skrypt");
    println!("  zlom --help           ta pomoc");
    println!("  zlom --version        wersja");
    println!();
    println!("W trybie interaktywnym wczytuje ~/.zlomrc, jeśli istnieje.");
    println!("W powłoce wpisz `help`, żeby zobaczyć komendy wbudowane.");
}

fn repl() -> i32 {
    let interactive = std::io::stdin().is_terminal();
    let mut shell = Shell::new(interactive);

    if interactive {
        if let Some(home) = shell.get_var("HOME").map(|s| s.to_string()) {
            let rc = format!("{home}/.zlomrc");
            if let Ok(content) = std::fs::read_to_string(&rc) {
                exec::run_script(&mut shell, &content);
            }
        }
    }

    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        if let Some(code) = shell.should_exit {
            return code;
        }
        if interactive {
            for note in shell.reap_jobs() {
                println!("{note}");
            }
            print!("{}", prompt(&shell));
            let _ = std::io::stdout().flush();
        }
        match lines.next() {
            None => {
                if interactive {
                    println!();
                }
                return shell.should_exit.unwrap_or(shell.last_status);
            }
            Some(Err(_)) => return shell.last_status,
            Some(Ok(line)) => {
                let line = line.trim().to_string();
                if line.is_empty() {
                    continue;
                }
                let expanded = expand_history(&shell, &line);
                shell.history.push(expanded.clone());
                exec::run_line_expanded(&mut shell, &expanded);
            }
        }
    }
}

fn prompt(shell: &Shell) -> String {
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "?".to_string());
    let shown = match shell.get_var("HOME") {
        Some(home) if cwd == home => "~".to_string(),
        Some(home) if cwd.starts_with(&format!("{home}/")) => {
            format!("~{}", &cwd[home.len()..])
        }
        _ => cwd,
    };
    if shell.last_status != 0 {
        format!("zlom:{shown} [{}]$ ", shell.last_status)
    } else {
        format!("zlom:{shown}$ ")
    }
}

/// Ekspansja historii: `!!` = poprzednia komenda, `!n` = komenda numer n.
fn expand_history(shell: &Shell, line: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '!' && i + 1 < chars.len() {
            if chars[i + 1] == '!' {
                if let Some(prev) = shell.history.last() {
                    out.push_str(prev);
                    i += 2;
                    continue;
                }
            } else if chars[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                let mut num = String::new();
                while j < chars.len() && chars[j].is_ascii_digit() {
                    num.push(chars[j]);
                    j += 1;
                }
                if let Ok(n) = num.parse::<usize>() {
                    if n >= 1 {
                        if let Some(entry) = shell.history.get(n - 1) {
                            out.push_str(entry);
                            i = j;
                            continue;
                        }
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_expansion() {
        let mut shell = Shell::new(false);
        shell.history.push("echo a".to_string());
        shell.history.push("echo b".to_string());
        assert_eq!(expand_history(&shell, "!!"), "echo b");
        assert_eq!(expand_history(&shell, "!1"), "echo a");
        assert_eq!(expand_history(&shell, "echo !"), "echo !");
    }
}
