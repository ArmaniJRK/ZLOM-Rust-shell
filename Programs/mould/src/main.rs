use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn usage() -> ExitCode {
    usage_to(true);
    ExitCode::from(2)
}

fn usage_to(err: bool) {
    let text = ("mouldc — kompilator języka MOULD do Rusta\n\
        mouldc build plik.mould [-o binarka] [--release]\n\
        mouldc run plik.mould [argumenty...]\n\
        mouldc check plik.mould\n\
        mouldc emit plik.mould [-o plik.rs]\n\
        mouldc fmt plik.mould [--check] [-o plik.mould]\n\
        mouldc suggest [prefiks] [--file plik.mould] [--json]\n\
        mouldc repl\n\
        mouldc -h | --help\n\
        mouldc --version\n")
        .to_string();
    if err {
        eprint!("{text}");
    } else {
        print!("{text}");
    }
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}
fn rustc(rs: &Path, out: &Path, release: bool) -> Result<(), String> {
    let mut cmd = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()));
    cmd.arg("--edition=2021");
    if release {
        cmd.arg("-O");
    }
    let status = cmd
        .arg(rs)
        .arg("-o")
        .arg(out)
        .status()
        .map_err(|e| format!("cannot start rustc: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("rustc failed".into())
    }
}
fn temp_rs(stem: &str) -> PathBuf {
    std::env::temp_dir().join(format!("mouldc-{}-{stem}.rs", std::process::id()))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        return usage();
    };
    if cmd == "--version" || cmd == "version" {
        println!("mouldc {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if cmd == "--help" || cmd == "-h" || cmd == "help" {
        usage_to(false);
        return ExitCode::SUCCESS;
    }
    if matches!(
        cmd,
        "build" | "run" | "check" | "emit" | "fmt" | "suggest" | "repl"
    ) && matches!(args.get(1).map(|s| s.as_str()), Some("-h" | "--help"))
    {
        usage_to(false);
        return ExitCode::SUCCESS;
    }
    if cmd == "repl" {
        if args.len() > 1 {
            return usage();
        }
        return cmd_repl();
    }
    if cmd == "fmt" {
        return cmd_fmt(&args[1..]);
    }
    if cmd == "suggest" {
        return cmd_suggest(&args[1..]);
    }
    let Some(file) = args.get(1) else {
        return usage();
    };
    let path = Path::new(file);
    // Kompilacja z pliku: import/use ładuje moduły względem katalogu
    // pliku głównego (geo.mould / geo/mod.mould).
    let rust = match mould::compile_file_to_rust(path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("mouldc: {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("app")
        .to_string();
    let mut output: Option<PathBuf> = None;
    let mut release = false;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                i += 1;
                output = args.get(i).map(PathBuf::from);
            }
            "--release" => release = true,
            "--" => {
                rest.extend_from_slice(&args[i + 1..]);
                break;
            }
            other => rest.push(other.to_string()),
        }
        i += 1;
    }
    match cmd {
        "check" => {
            println!("{file}: OK");
            ExitCode::SUCCESS
        }
        "emit" => match output {
            Some(p) => match std::fs::write(&p, rust) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    ExitCode::FAILURE
                }
            },
            None => {
                print!("{rust}");
                ExitCode::SUCCESS
            }
        },
        "build" => {
            let rs = temp_rs(&stem);
            if let Err(e) = std::fs::write(&rs, &rust) {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
            let out = output.unwrap_or_else(|| PathBuf::from(&stem));
            let r = rustc(&rs, &out, release);
            let _ = std::fs::remove_file(&rs);
            match r {
                Ok(()) => {
                    println!("zbudowano {}", out.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "run" => {
            let rs = temp_rs(&stem);
            let bin = std::env::temp_dir().join(format!("mouldc-{}-{stem}", std::process::id()));
            if let Err(e) = std::fs::write(&rs, &rust) {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
            if let Err(e) = rustc(&rs, &bin, release) {
                eprintln!("mouldc: {e}");
                let _ = std::fs::remove_file(&rs);
                return ExitCode::FAILURE;
            }
            let status = Command::new(&bin).args(&rest).status();
            let _ = std::fs::remove_file(&rs);
            let _ = std::fs::remove_file(&bin);
            match status {
                Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage(),
    }
}

fn cmd_fmt(args: &[String]) -> ExitCode {
    let mut check = false;
    let mut output: Option<PathBuf> = None;
    let mut file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => check = true,
            "-o" | "--output" => {
                i += 1;
                output = args.get(i).map(PathBuf::from);
            }
            other if !other.starts_with('-') && file.is_none() => file = Some(other.to_string()),
            other => {
                eprintln!("mouldc fmt: nieznana opcja {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let Some(file) = file else { return usage() };
    let source = match read(Path::new(&file)) {
        Ok(source) => source,
        Err(e) => {
            eprintln!("mouldc: {e}");
            return ExitCode::FAILURE;
        }
    };
    let formatted = match mould::format_source(&source) {
        Ok(formatted) => formatted,
        Err(e) => {
            eprintln!("mouldc: {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    if check {
        if formatted == source {
            println!("{file}: sformatowany");
            ExitCode::SUCCESS
        } else {
            eprintln!("{file}: wymaga formatowania (mouldc fmt {file})");
            ExitCode::FAILURE
        }
    } else {
        let target = output.unwrap_or_else(|| PathBuf::from(&file));
        match std::fs::write(&target, formatted) {
            Ok(()) => {
                println!("sformatowano {}", target.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("mouldc: {e}");
                ExitCode::FAILURE
            }
        }
    }
}

fn json_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn cmd_suggest(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut file: Option<String> = None;
    let mut prefix = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--file" => {
                i += 1;
                file = args.get(i).cloned();
            }
            other if !other.starts_with('-') => {
                if !prefix.is_empty() {
                    prefix.push(' ');
                }
                prefix.push_str(other);
            }
            other => {
                eprintln!("mouldc suggest: nieznana opcja {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let source = match &file {
        Some(path) => match read(Path::new(path)) {
            Ok(source) => Some(source),
            Err(e) => {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    // Prefiks z spacją traktujemy jak linię edytora (kontekst),
    // pojedyncze słowo jak prefiks dopełnienia.
    let suggestions = if prefix.contains(' ') || prefix.contains('{') {
        mould::suggest_in_line(&prefix, source.as_deref())
    } else {
        mould::suggest(&prefix, source.as_deref())
    };
    if json {
        let items: Vec<String> = suggestions
            .iter()
            .map(|s| {
                format!(
                    "{{\"text\":\"{}\",\"kind\":\"{}\",\"detail\":\"{}\"}}",
                    json_escape(&s.text),
                    s.kind,
                    json_escape(&s.detail)
                )
            })
            .collect();
        println!("[{}]", items.join(","));
    } else {
        for s in &suggestions {
            println!("{}\t{}\t{}", s.text, s.kind, s.detail);
        }
    }
    ExitCode::SUCCESS
}

// ---------- REPL ----------
//
// `mouldc repl`: interaktywna sesja MOULD. Definicje (fn/class/
// mould/...) i instrukcje akumulują się; gołe wyrażenie jest
// ewaluowane i wypisywane. Każda udana porcja kodu dokleja się do
// sesji i cała sesja jest kompilowana (mould -> Rust -> rustc)
// i uruchamiana od nowa, a wypisywana jest tylko nowa część
// wyjścia — dzięki temu `let x = 40;` potem `x + 2` działa,
// a wcześniejsze printy się nie powtarzają. Porcja, która się
// nie kompiluje albo kończy błędem wykonania, NIE wchodzi do
// sesji (nie zatruwa kolejnych ewaluacji).
//
// Działa też z rurą: `printf '40 + 2\n' | mouldc repl` wypisuje
// tylko wyniki (prompt i baner tylko na terminalu).
// Komendy: :help, :quit (też :exit), :clear.

const REPL_HELP: &str = "\
mouldc repl — interaktywna sesja MOULD
  <wyrażenie>        ewaluuj i wypisz wartość, np. 40 + 2
  let x = 40;        instrukcje i definicje zostają w sesji
  fn f[a: int] -> int { return a * 2; }
                     definicja może zajmować kilka linii
  :help              ta pomoc
  :clear             wyczyść sesję (definicje i zmienne)
  :quit              koniec (też :exit, Ctrl-D)
Porcja kodu z błędem kompilacji/wykonania nie wchodzi do sesji.
";

/// Bilans nawiasów {} [] () poza stringami i komentarzami.
/// >0: porcja niedokończona (czytaj dalej), <0: nadmiar zamknięć.
fn repl_balance(src: &str) -> i32 {
    let mut depth: i32 = 0;
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                while let Some(ch) = chars.next() {
                    match ch {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '#' => {
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'/') => {
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth -= 1,
            _ => {}
        }
    }
    depth
}

fn repl_first_word(src: &str) -> &str {
    let s = src.trim_start();
    let end = s
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(s.len());
    &s[..end]
}

/// Czy porcja może być gołym wyrażeniem do wypisania (a nie
/// instrukcją/definicją)? Kandydat i tak jest weryfikowany
/// kompilacją, z fallbackiem na postać surową (np. `x = 5`).
fn repl_maybe_expr(src: &str) -> bool {
    !matches!(
        repl_first_word(src),
        "fn" | "class"
            | "mould"
            | "let"
            | "var"
            | "const"
            | "if"
            | "while"
            | "for"
            | "return"
            | "print"
            | "try"
            | "throw"
            | "break"
            | "continue"
            | "manifest"
            | "capabilities"
            | "import"
            | "use"
            | "else"
    ) && !src.trim_start().starts_with('@')
}

/// Kompiluje i uruchamia całą sesję; zwraca jej stdout.
fn repl_run_session(chunks: &[String], counter: usize) -> Result<String, String> {
    let mut source = chunks.join("\n");
    // Instrukcja poziomu głównego: bez niej sesja z samym `fn main`
    // wywołałaby main przy definicji (compile_to_rust dokleja
    // wywołanie, gdy nie ma instrukcji). W REPL main woła użytkownik.
    source.push_str("\nlet __mould_repl_noop = 0;\n");
    let rust = mould::compile_to_rust(&source)?;
    let stem = format!("repl-{counter}");
    let rs = temp_rs(&stem);
    let bin = std::env::temp_dir().join(format!("mouldc-{}-{stem}", std::process::id()));
    let cleanup = |rs: &Path, bin: &Path| {
        let _ = std::fs::remove_file(rs);
        let _ = std::fs::remove_file(bin);
    };
    if let Err(e) = std::fs::write(&rs, &rust) {
        return Err(e.to_string());
    }
    let compiled = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()))
        .arg("--edition=2021")
        .arg(&rs)
        .arg("-o")
        .arg(&bin)
        .output();
    let compiled = match compiled {
        Ok(o) => o,
        Err(e) => {
            cleanup(&rs, &bin);
            return Err(format!("cannot start rustc: {e}"));
        }
    };
    if !compiled.status.success() {
        cleanup(&rs, &bin);
        let stderr = String::from_utf8_lossy(&compiled.stderr);
        // Pierwsza linia może być warningiem — pokaż właściwy error.
        let first = stderr
            .lines()
            .find(|l| l.starts_with("error"))
            .unwrap_or_else(|| stderr.lines().next().unwrap_or("rustc failed"));
        return Err(format!("rustc: {first}"));
    }
    let ran = Command::new(&bin).output();
    cleanup(&rs, &bin);
    match ran {
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            let detail = stderr
                .lines()
                .find(|l| l.contains("panicked") || l.contains("error"))
                .unwrap_or_else(|| {
                    stderr
                        .lines()
                        .next()
                        .unwrap_or("program zakończył się błędem")
                });
            Err(detail.trim().to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn cmd_repl() -> ExitCode {
    use std::io::{BufRead, IsTerminal, Write};
    let stdin = std::io::stdin();
    let interactive = stdin.is_terminal();
    let mut lines = stdin.lock().lines();
    if interactive {
        println!("mouldc repl — :help po pomoc, :quit kończy");
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut prev_stdout = String::new();
    let mut counter = 0usize;
    let mut pending = String::new();
    loop {
        if interactive {
            print!(
                "{}",
                if pending.is_empty() {
                    "mould> "
                } else {
                    "...> "
                }
            );
            let _ = std::io::stdout().flush();
        }
        let line = match lines.next() {
            Some(Ok(line)) => line,
            Some(Err(e)) => {
                eprintln!("mouldc repl: {e}");
                return ExitCode::FAILURE;
            }
            None => break, // EOF: dokończ pending poniżej
        };
        if pending.is_empty() {
            match line.trim() {
                ":quit" | ":exit" => return ExitCode::SUCCESS,
                ":help" => {
                    print!("{REPL_HELP}");
                    continue;
                }
                ":clear" => {
                    chunks.clear();
                    prev_stdout.clear();
                    if interactive {
                        println!("(sesja wyczyszczona)");
                    }
                    continue;
                }
                other if other.starts_with(':') => {
                    eprintln!("mouldc repl: nieznana komenda {other} (:help)");
                    continue;
                }
                "" => continue,
                _ => {}
            }
        }
        if !pending.is_empty() {
            pending.push('\n');
        }
        pending.push_str(&line);
        if pending.len() > 64 * 1024 {
            eprintln!("mouldc repl: porcja kodu za duża (limit 64 KiB)");
            pending.clear();
            continue;
        }
        if repl_balance(&pending) > 0 {
            continue; // niedokończona definicja/blok: czytaj dalej
        }
        let chunk = std::mem::take(&mut pending);
        repl_eval(&chunk, &mut chunks, &mut prev_stdout, &mut counter);
    }
    if !pending.trim().is_empty() {
        repl_eval(&pending, &mut chunks, &mut prev_stdout, &mut counter);
    }
    ExitCode::SUCCESS
}

fn repl_eval(chunk: &str, chunks: &mut Vec<String>, prev_stdout: &mut String, counter: &mut usize) {
    let trimmed = chunk.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') && !trimmed.contains('\n') {
        // Sam komentarz: nic do ewaluacji (shebang też).
        if !trimmed.contains('\n') {
            return;
        }
    }
    // Kandydaci: gołe wyrażenie najpierw jako print[...], potem
    // surowa porcja (instrukcja/definicja/przypisanie).
    let mut candidates: Vec<String> = Vec::new();
    if repl_maybe_expr(trimmed) {
        let expr = trimmed.trim_end_matches(';').trim();
        if !expr.is_empty() {
            candidates.push(format!("print[{expr}];"));
        }
    }
    candidates.push(chunk.to_string());

    let mut last_err = String::new();
    for candidate in candidates {
        let mut trial = chunks.clone();
        trial.push(candidate.clone());
        *counter += 1;
        match repl_run_session(&trial, *counter) {
            Ok(stdout) => {
                // Tylko nowa część wyjścia sesji.
                let delta = stdout.strip_prefix(prev_stdout.as_str()).unwrap_or(&stdout);
                print!("{delta}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
                *prev_stdout = stdout;
                chunks.push(candidate);
                return;
            }
            Err(e) => last_err = e,
        }
    }
    eprintln!("mouldc repl: {last_err}");
}
