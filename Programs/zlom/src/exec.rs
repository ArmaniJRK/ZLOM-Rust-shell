//! Wykonawca: listy komend, &&/||, potoki, przekierowania, tło.

use crate::builtins;
use crate::expand::{expand_word, expand_word_single};
use crate::lexer::tokenize;
use crate::parser::{parse, AndOr, CommandList, Pipeline, SimpleCommand};
use crate::shell::Shell;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::process::{Child, ChildStdout, Command, Stdio};

/// Wykonuje jedną linię (po ekspansji historii i aliasów robi to wywołujący).
pub fn run_line(shell: &mut Shell, line: &str) -> i32 {
    let tokens = match tokenize(line) {
        Ok(tokens) => tokens,
        Err(msg) => {
            eprintln!("zlom: {msg}");
            shell.last_status = 2;
            return 2;
        }
    };
    if tokens.is_empty() {
        return shell.last_status;
    }
    let list = match parse(tokens) {
        Ok(list) => list,
        Err(msg) => {
            eprintln!("zlom: błąd składni: {msg}");
            shell.last_status = 2;
            return 2;
        }
    };
    run_list(shell, &list)
}

/// Wykonuje skrypt linia po linii (source, plik skryptu, ~/.zlomrc).
/// v0.1 nie ma konstrukcji wielolinijkowych, więc linia = komenda.
pub fn run_script(shell: &mut Shell, content: &str) -> i32 {
    let mut status = shell.last_status;
    for line in content.lines() {
        if shell.should_exit.is_some() {
            break;
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        status = run_line_expanded(shell, line);
    }
    status
}

/// Linia z ekspansją aliasów przed parsowaniem. Alias rozwija się
/// na początku każdej komendy w linii (po ; && || | &), jak w bashu
/// dla aliasów zdefiniowanych wcześniej — także w tej samej linii,
/// jeśli definicja stoi przed separatorem, bo segmenty wykonujemy
/// po kolei przez run_line na całości po rozwinięciu znanych aliasów.
/// Uwaga: alias zdefiniowany w tej samej linii rozwija się dopiero
/// w następnej linii, dokładnie jak w bashu.
pub fn run_line_expanded(shell: &mut Shell, line: &str) -> i32 {
    let expanded = expand_aliases(shell, line);
    run_line(shell, &expanded)
}

fn expand_aliases(shell: &Shell, line: &str) -> String {
    if shell.aliases.is_empty() {
        return line.to_string();
    }
    let mut current = line.to_string();
    // Kilka przebiegów, żeby alias mógł wskazywać na inny alias.
    for _ in 0..10 {
        let next = expand_aliases_once(shell, &current);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

fn expand_aliases_once(shell: &Shell, line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut at_command_start = true;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' || c == '"' {
            // Cytowany fragment kopiujemy bez zmian.
            out.push(c);
            i += 1;
            while i < chars.len() && chars[i] != c {
                out.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                out.push(chars[i]);
                i += 1;
            }
            at_command_start = false;
            continue;
        }
        if at_command_start && (c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '-')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            match shell.aliases.get(&word) {
                Some(value) if !value.is_empty() => out.push_str(value),
                _ => out.push_str(&word),
            }
            at_command_start = false;
            continue;
        }
        out.push(c);
        i += 1;
        if matches!(c, ';' | '|' | '&') {
            at_command_start = true;
        } else if !c.is_whitespace() {
            at_command_start = false;
        }
    }
    out
}

fn run_list(shell: &mut Shell, list: &CommandList) -> i32 {
    let mut status = shell.last_status;
    for item in &list.items {
        if shell.should_exit.is_some() {
            break;
        }
        status = run_and_or(shell, item);
        shell.last_status = status;
    }
    status
}

fn run_and_or(shell: &mut Shell, item: &AndOr) -> i32 {
    let mut status = run_pipeline(shell, &item.first);
    shell.last_status = status;
    for (is_and, pipeline) in &item.rest {
        let should_run = if *is_and { status == 0 } else { status != 0 };
        if should_run {
            status = run_pipeline(shell, pipeline);
            shell.last_status = status;
        }
    }
    status
}

/// Wejście dla następnej komendy w potoku.
enum PipeInput {
    None,
    FromChild(ChildStdout),
    Bytes(Vec<u8>),
}

fn run_pipeline(shell: &mut Shell, pipeline: &Pipeline) -> i32 {
    let total = pipeline.commands.len();
    let mut input = PipeInput::None;
    let mut children: Vec<Child> = Vec::new();
    let mut last_status = 0;
    let mut last_was_builtin = false;

    for (idx, cmd) in pipeline.commands.iter().enumerate() {
        let is_last = idx + 1 == total;
        let expanded = expand_command(shell, cmd);

        // Same przypisania bez komendy: ustaw zmienne w powłoce.
        if expanded.words.is_empty() {
            for (name, value) in &expanded.assignments {
                let export = shell.exported.contains(name);
                shell.set_var(name, value, export);
            }
            // Przekierowania bez komendy tworzą pliki, jak w sh.
            if let Err(msg) = apply_redirects_only(&expanded) {
                eprintln!("zlom: {msg}");
                last_status = 1;
            } else {
                last_status = 0;
            }
            last_was_builtin = true;
            input = PipeInput::Bytes(Vec::new());
            continue;
        }

        let name = expanded.words[0].clone();
        let args = &expanded.words[1..];

        if builtins::is_builtin(&name) {
            // Builtin: wyjście do pliku, potoku (bufor) albo terminala.
            let mut captured: Vec<u8> = Vec::new();
            let status = run_builtin_with_redirects(
                shell,
                &name,
                args,
                &expanded,
                !is_last,
                &mut captured,
            );
            last_status = status;
            last_was_builtin = true;
            input = if is_last {
                PipeInput::None
            } else {
                PipeInput::Bytes(captured)
            };
            continue;
        }

        // Komenda zewnętrzna.
        match spawn_external(shell, &name, args, &expanded, input, !is_last) {
            Ok(child) => {
                input = PipeInput::None;
                if !is_last {
                    // stdout dziecka jest wejściem następnej komendy;
                    // wyjmujemy je, dziecko czeka w liście.
                    let mut child = child;
                    if let Some(stdout) = child.stdout.take() {
                        input = PipeInput::FromChild(stdout);
                    }
                    children.push(child);
                } else {
                    children.push(child);
                }
                last_was_builtin = false;
            }
            Err(status) => {
                last_status = status;
                last_was_builtin = false;
                input = PipeInput::Bytes(Vec::new());
                // Reszta potoku dostaje puste wejście, jak w sh.
                if is_last {
                    // status zostaje
                }
            }
        }
    }

    if pipeline.background {
        if let Some(child) = children.pop() {
            let pid = child.id();
            let desc = describe_pipeline(pipeline);
            let id = shell.add_job(pid, child, desc);
            println!("[{id}] {pid}");
            // Wcześniejsze dzieci potoku zbieramy w wątku, żeby nie wisiały zombie.
            for mut child in children {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            return 0;
        }
        return 0;
    }

    // Czekamy na wszystkie dzieci; status = ostatnia komenda potoku.
    let mut status = last_status;
    let count = children.len();
    for (idx, mut child) in children.into_iter().enumerate() {
        let code = child
            .wait()
            .map(|s| s.code().unwrap_or(1))
            .unwrap_or(1);
        if idx + 1 == count && !last_was_builtin {
            status = code;
        }
    }
    status
}

struct ExpandedCommand {
    assignments: Vec<(String, String)>,
    words: Vec<String>,
    redirects: Vec<(u8, bool, String)>,
}

fn expand_command(shell: &Shell, cmd: &SimpleCommand) -> ExpandedCommand {
    let assignments = cmd
        .assignments
        .iter()
        .map(|(name, word)| (name.clone(), expand_word_single(shell, word)))
        .collect();
    let mut words = Vec::new();
    for word in &cmd.words {
        words.extend(expand_word(shell, word));
    }
    let redirects = cmd
        .redirects
        .iter()
        .map(|r| (r.fd, r.append, expand_word_single(shell, &r.target)))
        .collect();
    ExpandedCommand {
        assignments,
        words,
        redirects,
    }
}

fn open_redirect(fd: u8, append: bool, target: &str) -> Result<File, String> {
    let result = if fd == 0 {
        File::open(target)
    } else if append {
        OpenOptions::new().create(true).append(true).open(target)
    } else {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(target)
    };
    result.map_err(|e| format!("{target}: {e}"))
}

fn apply_redirects_only(cmd: &ExpandedCommand) -> Result<(), String> {
    for (fd, append, target) in &cmd.redirects {
        open_redirect(*fd, *append, target)?;
    }
    Ok(())
}

fn run_builtin_with_redirects(
    shell: &mut Shell,
    name: &str,
    args: &[String],
    cmd: &ExpandedCommand,
    to_pipe: bool,
    captured: &mut Vec<u8>,
) -> i32 {
    // Przypisania przed builtinem działają tylko na czas komendy.
    let saved: Vec<(String, Option<String>, bool)> = cmd
        .assignments
        .iter()
        .map(|(n, _)| {
            (
                n.clone(),
                shell.vars.get(n).cloned(),
                shell.exported.contains(n),
            )
        })
        .collect();
    for (n, v) in &cmd.assignments {
        shell.set_var(n, v, true);
    }

    // Otwórz przekierowania wyjścia/błędów; wejście builtin ignoruje.
    let mut out_file: Option<File> = None;
    let mut err_file: Option<File> = None;
    for (fd, append, target) in &cmd.redirects {
        match open_redirect(*fd, *append, target) {
            Ok(file) => match fd {
                1 => out_file = Some(file),
                2 => err_file = Some(file),
                _ => {}
            },
            Err(msg) => {
                eprintln!("zlom: {msg}");
                restore_vars(shell, saved);
                return 1;
            }
        }
    }

    let stdout = io::stdout();
    let stderr = io::stderr();
    let mut out_lock;
    let mut err_lock;
    let out: &mut dyn Write = if let Some(file) = out_file.as_mut() {
        file
    } else if to_pipe {
        captured
    } else {
        out_lock = stdout.lock();
        &mut out_lock
    };
    let err: &mut dyn Write = if let Some(file) = err_file.as_mut() {
        file
    } else {
        err_lock = stderr.lock();
        &mut err_lock
    };

    let status = builtins::run(shell, name, args, out, err).unwrap_or(127);
    let _ = out.flush();
    restore_vars(shell, saved);
    status
}

fn restore_vars(shell: &mut Shell, saved: Vec<(String, Option<String>, bool)>) {
    for (name, old, was_exported) in saved {
        match old {
            Some(value) => {
                shell.vars.insert(name.clone(), value);
                if was_exported {
                    shell.exported.insert(name);
                } else {
                    shell.exported.remove(&name);
                }
            }
            None => shell.unset_var(&name),
        }
    }
}

fn spawn_external(
    shell: &Shell,
    name: &str,
    args: &[String],
    cmd: &ExpandedCommand,
    input: PipeInput,
    to_pipe: bool,
) -> Result<Child, i32> {
    let mut command = Command::new(name);
    command.args(args);
    command.env_clear();
    for (key, value) in shell.child_env() {
        command.env(key, value);
    }
    for (key, value) in &cmd.assignments {
        command.env(key, value);
    }

    // stdin: przekierowanie > potok > dziedziczenie.
    let mut pending_bytes: Option<Vec<u8>> = None;
    let mut stdin_set = false;
    for (fd, append, target) in &cmd.redirects {
        if *fd == 0 {
            match open_redirect(*fd, *append, target) {
                Ok(file) => {
                    command.stdin(Stdio::from(file));
                    stdin_set = true;
                }
                Err(msg) => {
                    eprintln!("zlom: {msg}");
                    return Err(1);
                }
            }
        }
    }
    if !stdin_set {
        match input {
            PipeInput::None => {
                command.stdin(Stdio::inherit());
            }
            PipeInput::FromChild(stdout) => {
                command.stdin(Stdio::from(stdout));
            }
            PipeInput::Bytes(bytes) => {
                command.stdin(Stdio::piped());
                pending_bytes = Some(bytes);
            }
        }
    }

    // stdout: przekierowanie > potok > dziedziczenie.
    let mut stdout_set = false;
    for (fd, append, target) in &cmd.redirects {
        if *fd == 1 {
            match open_redirect(*fd, *append, target) {
                Ok(file) => {
                    command.stdout(Stdio::from(file));
                    stdout_set = true;
                }
                Err(msg) => {
                    eprintln!("zlom: {msg}");
                    return Err(1);
                }
            }
        }
    }
    if !stdout_set {
        if to_pipe {
            command.stdout(Stdio::piped());
        } else {
            command.stdout(Stdio::inherit());
        }
    }

    // stderr: przekierowanie albo dziedziczenie.
    let mut stderr_set = false;
    for (fd, append, target) in &cmd.redirects {
        if *fd == 2 {
            match open_redirect(*fd, *append, target) {
                Ok(file) => {
                    command.stderr(Stdio::from(file));
                    stderr_set = true;
                }
                Err(msg) => {
                    eprintln!("zlom: {msg}");
                    return Err(1);
                }
            }
        }
    }
    if !stderr_set {
        command.stderr(Stdio::inherit());
    }

    match command.spawn() {
        Ok(mut child) => {
            if let Some(bytes) = pending_bytes {
                if let Some(mut stdin) = child.stdin.take() {
                    std::thread::spawn(move || {
                        let _ = stdin.write_all(&bytes);
                    });
                }
            }
            Ok(child)
        }
        Err(e) => {
            if e.kind() == io::ErrorKind::NotFound {
                eprintln!("zlom: {name}: nie znaleziono komendy");
                Err(127)
            } else if e.kind() == io::ErrorKind::PermissionDenied {
                eprintln!("zlom: {name}: brak uprawnień");
                Err(126)
            } else {
                eprintln!("zlom: {name}: {e}");
                Err(126)
            }
        }
    }
}

fn describe_pipeline(pipeline: &Pipeline) -> String {
    let mut parts = Vec::new();
    for cmd in &pipeline.commands {
        let mut words = Vec::new();
        for word in &cmd.words {
            if let Some(lit) = word.as_literal() {
                words.push(lit);
            } else {
                words.push("...".to_string());
            }
        }
        parts.push(words.join(" "));
    }
    parts.join(" | ")
}
