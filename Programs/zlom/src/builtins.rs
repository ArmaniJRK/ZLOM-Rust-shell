//! Komendy wbudowane ZLOM-a.
//!
//! Każda zwraca status wyjścia i pisze do przekazanych strumieni,
//! dzięki czemu działa też w potoku i z przekierowaniem.

use crate::shell::Shell;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const BUILTINS: &[(&str, &str)] = &[
    ("alias", "alias [nazwa='wartość'] — pokaż lub ustaw aliasy"),
    ("cd", "cd [katalog|-|~] — zmień katalog (domyślnie $HOME)"),
    ("echo", "echo [-n] [-e] [tekst...] — wypisz tekst"),
    ("env", "env — wypisz wyeksportowane zmienne"),
    ("exit", "exit [kod] — zakończ powłokę"),
    ("export", "export [NAZWA[=wartość]...] — eksportuj zmienne do procesów potomnych"),
    ("false", "false — zwróć status 1"),
    ("fg", "fg [%id] — czekaj na zadanie z tła"),
    ("help", "help [komenda] — pomoc"),
    ("history", "history — historia komend tej sesji (!! i !n rozwijają)"),
    ("jobs", "jobs — zadania w tle"),
    ("kill", "kill [-SYGNAŁ] pid... — wyślij sygnał (przez zewnętrzny kill)"),
    ("pwd", "pwd — bieżący katalog"),
    ("set", "set — wszystkie zmienne powłoki"),
    ("source", "source plik — wykonaj plik w bieżącej powłoce (też: .)"),
    ("test", "test wyrażenie / [ wyrażenie ] — -e -f -d -z -n = != -eq -ne -lt -gt !"),
    ("true", "true — zwróć status 0"),
    ("type", "type nazwa... — czym jest nazwa (builtin/alias/plik)"),
    ("unalias", "unalias nazwa... — usuń aliasy"),
    ("unset", "unset NAZWA... — usuń zmienne"),
    ("wait", "wait [%id|pid] — czekaj na zadania w tle"),
    ("which", "which nazwa... — ścieżka komendy w PATH"),
];

pub fn is_builtin(name: &str) -> bool {
    name == "." || name == "[" || BUILTINS.iter().any(|(n, _)| *n == name)
}

/// Uruchamia builtin. `args` bez nazwy komendy.
/// Zwraca None, jeśli `name` nie jest builtinem.
pub fn run(
    shell: &mut Shell,
    name: &str,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Option<i32> {
    let status = match name {
        "cd" => cmd_cd(shell, args, err),
        "pwd" => {
            let cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let _ = writeln!(out, "{cwd}");
            0
        }
        "echo" => cmd_echo(args, out),
        "export" => cmd_export(shell, args, out, err),
        "unset" => {
            for name in args {
                shell.unset_var(name);
            }
            0
        }
        "env" => {
            for (key, value) in shell.child_env() {
                let _ = writeln!(out, "{key}={value}");
            }
            0
        }
        "set" => {
            for (key, value) in &shell.vars {
                let _ = writeln!(out, "{key}={value}");
            }
            0
        }
        "exit" => {
            let code = match args.first() {
                Some(arg) => match arg.parse::<i32>() {
                    Ok(code) => code,
                    Err(_) => {
                        let _ = writeln!(err, "zlom: exit: {arg}: nieprawidłowy kod");
                        2
                    }
                },
                None => shell.last_status,
            };
            shell.should_exit = Some(code);
            code
        }
        "help" => cmd_help(args, out, err),
        "history" => {
            for (idx, entry) in shell.history.iter().enumerate() {
                let _ = writeln!(out, "{:5}  {}", idx + 1, entry);
            }
            0
        }
        "alias" => cmd_alias(shell, args, out, err),
        "unalias" => {
            let mut status = 0;
            for name in args {
                if shell.aliases.remove(name).is_none() {
                    let _ = writeln!(err, "zlom: unalias: {name}: brak aliasu");
                    status = 1;
                }
            }
            status
        }
        "source" | "." => cmd_source(shell, args, err),
        "true" => 0,
        "false" => 1,
        "test" => cmd_test(args, err),
        "[" => {
            if args.last().map(|s| s.as_str()) == Some("]") {
                cmd_test(&args[..args.len() - 1], err)
            } else {
                let _ = writeln!(err, "zlom: [: brak zamykającego ]");
                2
            }
        }
        "which" => cmd_which(shell, args, out, err, false),
        "type" => cmd_which(shell, args, out, err, true),
        "jobs" => cmd_jobs(shell, out),
        "fg" => cmd_fg(shell, args, out, err),
        "wait" => cmd_wait(shell, args, err),
        "kill" => cmd_kill(args, err),
        _ => return None,
    };
    Some(status)
}

fn cmd_cd(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    let target = match args.first().map(|s| s.as_str()) {
        None | Some("~") => match shell.get_var("HOME") {
            Some(home) => home.to_string(),
            None => {
                let _ = writeln!(err, "zlom: cd: HOME nieustawione");
                return 1;
            }
        },
        Some("-") => match shell.get_var("OLDPWD") {
            Some(old) => old.to_string(),
            None => {
                let _ = writeln!(err, "zlom: cd: OLDPWD nieustawione");
                return 1;
            }
        },
        Some(dir) => dir.to_string(),
    };
    let old = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    match std::env::set_current_dir(&target) {
        Ok(()) => {
            let new = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| target.clone());
            shell.set_var("OLDPWD", &old, true);
            shell.set_var("PWD", &new, true);
            0
        }
        Err(e) => {
            let _ = writeln!(err, "zlom: cd: {target}: {e}");
            1
        }
    }
}

fn cmd_echo(args: &[String], out: &mut dyn Write) -> i32 {
    let mut newline = true;
    let mut escapes = false;
    let mut rest = args;
    while let Some(first) = rest.first() {
        match first.as_str() {
            "-n" => newline = false,
            "-e" => escapes = true,
            "-ne" | "-en" => {
                newline = false;
                escapes = true;
            }
            _ => break,
        }
        rest = &rest[1..];
    }
    let mut text = rest.join(" ");
    if escapes {
        text = text
            .replace("\\n", "\n")
            .replace("\\t", "\t")
            .replace("\\\\", "\\");
    }
    if newline {
        let _ = writeln!(out, "{text}");
    } else {
        let _ = write!(out, "{text}");
        let _ = out.flush();
    }
    0
}

fn cmd_export(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let mut names: Vec<&String> = shell.exported.iter().collect();
        names.sort();
        for name in names {
            if let Some(value) = shell.get_var(name) {
                let _ = writeln!(out, "export {name}={value}");
            }
        }
        return 0;
    }
    let mut status = 0;
    for arg in args {
        match arg.split_once('=') {
            Some((name, value)) if crate::lexer::is_valid_name(name) => {
                shell.set_var(name, value, true);
            }
            None if crate::lexer::is_valid_name(arg) => {
                if !shell.vars.contains_key(arg) {
                    shell.set_var(arg, "", true);
                } else {
                    shell.exported.insert(arg.clone());
                }
            }
            _ => {
                let _ = writeln!(err, "zlom: export: {arg}: nieprawidłowa nazwa");
                status = 1;
            }
        }
    }
    status
}

fn cmd_help(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match args.first() {
        None => {
            let _ = writeln!(out, "ZLOM {} — komendy wbudowane:", env!("CARGO_PKG_VERSION"));
            for (_, desc) in BUILTINS {
                let _ = writeln!(out, "  {desc}");
            }
            let _ = writeln!(out, "Składnia: | potok, > >> < 2> 2>> przekierowania, ; && || &, $VAR ${{VAR}} $? $$, ~, glob * ? [...]");
            0
        }
        Some(name) => {
            let name = if name == "." { "source" } else { name.as_str() };
            match BUILTINS.iter().find(|(n, _)| *n == name) {
                Some((_, desc)) => {
                    let _ = writeln!(out, "{desc}");
                    0
                }
                None => {
                    let _ = writeln!(err, "zlom: help: {name}: brak pomocy (nie builtin)");
                    1
                }
            }
        }
    }
}

fn cmd_alias(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if args.is_empty() {
        for (name, value) in &shell.aliases {
            let _ = writeln!(out, "alias {name}='{value}'");
        }
        return 0;
    }
    let mut status = 0;
    for arg in args {
        match arg.split_once('=') {
            Some((name, value)) if !name.is_empty() => {
                shell.aliases.insert(name.to_string(), value.to_string());
            }
            _ => match shell.aliases.get(arg) {
                Some(value) => {
                    let _ = writeln!(out, "alias {arg}='{value}'");
                }
                None => {
                    let _ = writeln!(err, "zlom: alias: {arg}: brak aliasu");
                    status = 1;
                }
            },
        }
    }
    status
}

fn cmd_source(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    let path = match args.first() {
        Some(p) => p,
        None => {
            let _ = writeln!(err, "zlom: source: brak pliku");
            return 2;
        }
    };
    match std::fs::read_to_string(path) {
        Ok(content) => crate::exec::run_script(shell, &content),
        Err(e) => {
            let _ = writeln!(err, "zlom: source: {path}: {e}");
            1
        }
    }
}

fn cmd_test(args: &[String], err: &mut dyn Write) -> i32 {
    match eval_test(args) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(msg) => {
            let _ = writeln!(err, "zlom: test: {msg}");
            2
        }
    }
}

fn eval_test(args: &[String]) -> Result<bool, String> {
    match args.len() {
        0 => Ok(false),
        1 => Ok(!args[0].is_empty()),
        2 => {
            let (op, arg) = (args[0].as_str(), args[1].as_str());
            match op {
                "!" => Ok(args[1].is_empty()),
                "-e" => Ok(Path::new(arg).exists()),
                "-f" => Ok(Path::new(arg).is_file()),
                "-d" => Ok(Path::new(arg).is_dir()),
                "-z" => Ok(arg.is_empty()),
                "-n" => Ok(!arg.is_empty()),
                _ => Err(format!("nieznany operator: {op}")),
            }
        }
        3 => {
            if args[0] == "!" {
                return Ok(!eval_test(&args[1..])?);
            }
            let (a, op, b) = (args[0].as_str(), args[1].as_str(), args[2].as_str());
            match op {
                "=" | "==" => Ok(a == b),
                "!=" => Ok(a != b),
                "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
                    let x: i64 = a.parse().map_err(|_| format!("nie liczba: {a}"))?;
                    let y: i64 = b.parse().map_err(|_| format!("nie liczba: {b}"))?;
                    Ok(match op {
                        "-eq" => x == y,
                        "-ne" => x != y,
                        "-lt" => x < y,
                        "-le" => x <= y,
                        "-gt" => x > y,
                        _ => x >= y,
                    })
                }
                _ => Err(format!("nieznany operator: {op}")),
            }
        }
        _ => Err("za dużo argumentów (v0.1 bez -a/-o)".to_string()),
    }
}

/// Szuka wykonywalnego pliku w PATH powłoki.
pub fn find_in_path(shell: &Shell, name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return if is_executable(&path) { Some(path) } else { None };
    }
    let path_var = shell.get_var("PATH").unwrap_or("");
    for dir in path_var.split(':') {
        let dir = if dir.is_empty() { "." } else { dir };
        let candidate = Path::new(dir).join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

fn cmd_which(
    shell: &Shell,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
    type_mode: bool,
) -> i32 {
    let mut status = 0;
    for name in args {
        if type_mode {
            if let Some(value) = shell.aliases.get(name) {
                let _ = writeln!(out, "{name} jest aliasem dla '{value}'");
                continue;
            }
            if is_builtin(name) {
                let _ = writeln!(out, "{name} jest komendą wbudowaną ZLOM-a");
                continue;
            }
        }
        match find_in_path(shell, name) {
            Some(path) => {
                if type_mode {
                    let _ = writeln!(out, "{name} jest {}", path.display());
                } else {
                    let _ = writeln!(out, "{}", path.display());
                }
            }
            None => {
                let _ = writeln!(err, "zlom: {}: {name}: nie znaleziono", if type_mode { "type" } else { "which" });
                status = 1;
            }
        }
    }
    status
}

fn cmd_jobs(shell: &mut Shell, out: &mut dyn Write) -> i32 {
    for note in shell.reap_jobs() {
        let _ = writeln!(out, "{note}");
    }
    for job in &shell.jobs {
        let _ = writeln!(out, "[{}] {} Running {}", job.id, job.pid, job.command);
    }
    0
}

fn find_job<'a>(shell: &'a mut Shell, arg: Option<&String>) -> Option<usize> {
    match arg {
        None => shell.jobs.last().map(|j| j.id),
        Some(a) => {
            if let Some(id) = a.strip_prefix('%') {
                id.parse().ok()
            } else {
                // goły pid
                a.parse::<u32>()
                    .ok()
                    .and_then(|pid| shell.jobs.iter().find(|j| j.pid == pid).map(|j| j.id))
            }
        }
    }
}

fn cmd_fg(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let id = match find_job(shell, args.first()) {
        Some(id) => id,
        None => {
            let _ = writeln!(err, "zlom: fg: brak zadania");
            return 1;
        }
    };
    let pos = match shell.jobs.iter().position(|j| j.id == id) {
        Some(pos) => pos,
        None => {
            let _ = writeln!(err, "zlom: fg: %{id}: brak zadania");
            return 1;
        }
    };
    let mut job = shell.jobs.remove(pos);
    let _ = writeln!(out, "{}", job.command);
    match job.child.as_mut() {
        Some(child) => child
            .wait()
            .map(|s| s.code().unwrap_or(1))
            .unwrap_or(1),
        None => 0,
    }
}

fn cmd_wait(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let mut status = 0;
        for mut job in shell.jobs.drain(..) {
            if let Some(child) = job.child.as_mut() {
                status = child.wait().map(|s| s.code().unwrap_or(1)).unwrap_or(1);
            }
        }
        return status;
    }
    let id = match find_job(shell, args.first()) {
        Some(id) => id,
        None => {
            let _ = writeln!(err, "zlom: wait: brak zadania");
            return 127;
        }
    };
    match shell.jobs.iter().position(|j| j.id == id) {
        Some(pos) => {
            let mut job = shell.jobs.remove(pos);
            match job.child.as_mut() {
                Some(child) => child.wait().map(|s| s.code().unwrap_or(1)).unwrap_or(1),
                None => 0,
            }
        }
        None => 127,
    }
}

fn cmd_kill(args: &[String], err: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let _ = writeln!(err, "zlom: kill: brak pid");
        return 2;
    }
    // Bez crate'a libc nie wyślemy sygnału sami — delegujemy do /bin/kill
    // albo kill z PATH. Uczciwy limit v0.1, udokumentowany w README.
    let program = if Path::new("/bin/kill").exists() {
        "/bin/kill"
    } else {
        "kill"
    };
    match std::process::Command::new(program).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            let _ = writeln!(err, "zlom: kill: {e}");
            1
        }
    }
}
