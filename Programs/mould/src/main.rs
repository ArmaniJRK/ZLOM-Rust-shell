use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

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
    // Limit 2 MiB + zwykły plik: fmt/suggest nie wczytają dowolnie
    // dużego pliku ani nie zawisną na FIFO.
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: nie jest zwykłym plikiem", path.display()));
    }
    if meta.len() > 2 * 1024 * 1024 {
        return Err(format!("{}: źródło za duże (limit 2 MiB)", path.display()));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = String::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if text.len() > 2 * 1024 * 1024 {
        return Err(format!("{}: źródło za duże (limit 2 MiB)", path.display()));
    }
    Ok(text)
}

/// Zapis bez podążania za symlinkiem (emit/fmt -o): podstawiony
/// link nie przekieruje zapisu poza wskazany plik.
fn write_no_follow(path: &Path, data: &str) -> Result<(), String> {
    if path
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink() || !m.is_file())
        .unwrap_or(false)
    {
        return Err(format!(
            "{}: symlink/nie-zwykły plik odrzucony",
            path.display()
        ));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o644);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        opts.custom_flags(0o400_000 | 0o4000);
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        opts.custom_flags(0x0100 | 0o4000);
    }
    use std::io::Write as _;
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    file.write_all(data.as_bytes()).map_err(|e| e.to_string())
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Prywatny katalog tymczasowy 0700, losowa nazwa, atomowe
/// utworzenie: przewidywalny mouldc-<pid>-<stem> w /tmp pozwalał
/// innemu użytkownikowi podstawić symlink/binarkę do wykonania.
fn private_temp_dir() -> Result<TempDir, String> {
    for _ in 0..16 {
        let mut buf = [0u8; 8];
        let suffix =
            match std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)) {
                Ok(()) => buf.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                Err(_) => format!(
                    "{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0)
                ),
            };
        let dir = std::env::temp_dir().join(format!("mouldc-{suffix}"));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => return Ok(TempDir(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("nie mogę utworzyć unikalnego katalogu tymczasowego".into())
}

fn write_private(path: &Path, data: &str) -> Result<(), String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write as _;
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    file.write_all(data.as_bytes()).map_err(|e| e.to_string())
}

/// rustc tylko ze ścieżki bezwzględnej albo absolutnych wpisów
/// PATH: względny/pusty wpis PATH wybierał ./rustc z katalogu
/// roboczego (podstawiony kompilator = wykonanie cudzego kodu).
fn rustc_program() -> Result<PathBuf, String> {
    let wanted = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let path = PathBuf::from(&wanted);
    if path.components().count() > 1 {
        return Ok(path);
    }
    let exe = if cfg!(windows) {
        format!("{wanted}.exe")
    } else {
        wanted.clone()
    };
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            if !dir.is_absolute() {
                continue;
            }
            let candidate = dir.join(&exe);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!("cannot find {wanted} in absolute PATH entries"))
}

/// Proces z limitem czasu i wyjścia (REPL): nieskończona pętla
/// porcji kodu nie zawiesi sesji, zalew stdout nie zje pamięci.
/// Sekrety SWAPSRV nie przechodzą do dziecka.
fn run_capped(cmd: &mut Command, timeout: Duration) -> Result<(bool, Vec<u8>, Vec<u8>), String> {
    cmd.env_remove("SWAPSRV_TOKEN")
        .env_remove("SWAPSRV_SIGN_KEY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.take(1024 * 1024 + 1).read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = err_pipe.as_mut() {
            let _ = pipe.take(1024 * 1024 + 1).read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("przekroczony limit czasu {} s", timeout.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    if stdout.len() > 1024 * 1024 || stderr.len() > 1024 * 1024 {
        return Err("wyjście przekracza limit 1 MiB".into());
    }
    Ok((status.success(), stdout, stderr))
}
fn rustc(rs: &Path, out: &Path, release: bool) -> Result<(), String> {
    // Wyjście build nie może być symlinkiem: rustc podążyłby za nim.
    if out
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink() || !m.is_file())
        .unwrap_or(false)
    {
        return Err(format!(
            "{}: symlink/nie-zwykły plik odrzucony",
            out.display()
        ));
    }
    let mut cmd = Command::new(rustc_program()?);
    cmd.env_remove("SWAPSRV_TOKEN")
        .env_remove("SWAPSRV_SIGN_KEY");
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
    mould::swapsrv_autostart::ensure_for_args(&args, "mouldc");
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
            Some(p) => match write_no_follow(&p, &rust) {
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
            let dir = match private_temp_dir() {
                Ok(dir) => dir,
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let rs = dir.0.join("program.rs");
            if let Err(e) = write_private(&rs, &rust) {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
            let out = output.unwrap_or_else(|| PathBuf::from(&stem));
            let r = rustc(&rs, &out, release);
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
            let dir = match private_temp_dir() {
                Ok(dir) => dir,
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let rs = dir.0.join("program.rs");
            let bin = dir.0.join(if cfg!(windows) {
                "program.exe"
            } else {
                "program"
            });
            if let Err(e) = write_private(&rs, &rust) {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
            if let Err(e) = rustc(&rs, &bin, release) {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
            let status = Command::new(&bin)
                .args(&rest)
                .env_remove("SWAPSRV_TOKEN")
                .env_remove("SWAPSRV_SIGN_KEY")
                .status();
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
        match write_no_follow(&target, &formatted) {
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
fn repl_run_session(chunks: &[String], _counter: usize) -> Result<String, String> {
    let mut source = chunks.join("\n");
    // Instrukcja poziomu głównego: bez niej sesja z samym `fn main`
    // wywołałaby main przy definicji (compile_to_rust dokleja
    // wywołanie, gdy nie ma instrukcji). W REPL main woła użytkownik.
    source.push_str("\nlet __mould_repl_noop = 0;\n");
    let rust = mould::compile_to_rust(&source)?;
    let dir = private_temp_dir()?;
    let rs = dir.0.join("repl.rs");
    let bin = dir.0.join(if cfg!(windows) { "repl.exe" } else { "repl" });
    write_private(&rs, &rust)?;
    let compiled = run_capped(
        Command::new(rustc_program()?)
            .arg("--edition=2021")
            .arg(&rs)
            .arg("-o")
            .arg(&bin),
        Duration::from_secs(30),
    )
    .map_err(|e| format!("rustc: {e}"))?;
    if !compiled.0 {
        let stderr = String::from_utf8_lossy(&compiled.2);
        let first = stderr
            .lines()
            .find(|l| l.starts_with("error"))
            .unwrap_or_else(|| stderr.lines().next().unwrap_or("rustc failed"));
        return Err(format!("rustc: {first}"));
    }
    let ran = run_capped(&mut Command::new(&bin), Duration::from_secs(10))?;
    if ran.0 {
        Ok(String::from_utf8_lossy(&ran.1).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&ran.2);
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

    // Limit sesji: całość jest rekompilowana przy każdej porcji,
    // więc nieograniczona sesja to nieograniczony czas/pamięć.
    let session_bytes: usize = chunks.iter().map(|c| c.len()).sum();
    if session_bytes + chunk.len() > 256 * 1024 || chunks.len() >= 1000 {
        eprintln!("mouldc repl: sesja za duża (limit 256 KiB/1000 porcji, :clear)");
        return;
    }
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
