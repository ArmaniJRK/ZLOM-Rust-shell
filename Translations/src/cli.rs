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
//!
//! Bezpieczeństwo (audyt 2026-12-30, `docs/audit.md`):
//! - wejście ograniczone do [`crate::MAX_SOURCE_BYTES`], plik wejściowy
//!   musi być zwykłym plikiem (FIFO/urządzenie nie zawiesi CLI),
//! - `-o` nie podąża za symlinkiem i nie pisze do FIFO/urządzenia;
//!   nowy plik wyjściowy powstaje z prawami 0600,
//! - `--run` pracuje w losowym katalogu tymczasowym tworzonym atomowo
//!   z prawami 0700, komendy wołane są bez shella (argv), a programy
//!   z PATH rozwiązywane są tylko z bezwzględnych wpisów PATH
//!   (wpis `.`/pusty nie podstawi binarki z bieżącego katalogu),
//! - argumenty spoza UTF-8 nie panikują, nazwy plików w komunikatach
//!   są czyszczone z sekwencji sterujących terminala.

use crate::{translate, Language, MAX_SOURCE_BYTES};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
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
        Language::Mould => "mould",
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

Bez pliku wejściowego (albo z -) czyta ze stdin. Bez -o (albo z -o -) pisze na stdout.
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

/// Czyści tekst do wypisania na terminal: znaki sterujące (w tym ESC
/// z sekwencji ANSI) i separatory linii zamienia na `?`, żeby nazwa
/// pliku/opcja z wejścia nie wstrzyknęła sekwencji sterujących.
pub fn sanitize_terminal(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{0085}') {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// Komunikat błędu na stderr, z czyszczeniem sekwencji sterujących.
pub fn err_line(message: &str) {
    let _ = writeln!(std::io::stderr(), "{}", sanitize_terminal(message));
}

/// Pisze na stdout bez paniki przy zamkniętej rurze (EPIPE = cichy 0,
/// jak przy `py2rust plik | head`).
pub fn write_stdout(text: &str) -> ExitCode {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            err_line(&format!("błąd zapisu na stdout: {e}"));
            ExitCode::FAILURE
        }
    }
}

/// Czyta źródło z pliku (zwykły plik, limit rozmiaru) albo ze stdin
/// (też z limitem — `/dev/zero`/nieskończona rura nie zje pamięci).
pub fn read_source(input: Option<&Path>) -> std::io::Result<String> {
    let limit = (MAX_SOURCE_BYTES + 1) as u64;
    let mut text = String::new();
    match input {
        Some(path) => {
            // Najpierw metadata (podąża za symlinkiem jawnie wskazanym
            // przez użytkownika), dopiero potem open: samo otwarcie
            // FIFO do czytania blokuje do pojawienia się pisarza,
            // więc sprawdzenie po open byłoby za późno. O_NONBLOCK
            // zamyka wyścig podmiany pliku na FIFO między sprawdzeniem
            // a otwarciem (dla zwykłego pliku jest bez znaczenia).
            if !std::fs::metadata(path)?.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "plik wejściowy nie jest zwykłym plikiem",
                ));
            }
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.custom_flags(0o4000); // O_NONBLOCK
            }
            let file = opts.open(path)?;
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "plik wejściowy nie jest zwykłym plikiem",
                ));
            }
            if meta.len() > MAX_SOURCE_BYTES as u64 {
                return Err(too_large(meta.len()));
            }
            file.take(limit).read_to_string(&mut text)?;
        }
        None => {
            std::io::stdin()
                .lock()
                .take(limit)
                .read_to_string(&mut text)?;
        }
    }
    if text.len() > MAX_SOURCE_BYTES {
        return Err(too_large(text.len() as u64));
    }
    Ok(text)
}

fn too_large(size: u64) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("źródło za duże: ponad {size} bajtów (limit {MAX_SOURCE_BYTES})"),
    )
}

/// Zapisuje wynik do `-o`: odmawia symlinka (nie nadpisze celu
/// podstawionego linku), FIFO i urządzeń; nowy plik ma prawa 0600,
/// istniejący zwykły plik jest obcinany z zachowaniem jego praw.
/// Ścieżka jest jawna decyzją użytkownika (`../` dozwolone) — chronimy
/// przed podstawieniem, nie przed samym użytkownikiem.
pub fn write_output(path: &Path, contents: &str) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "plik wyjściowy jest symlinkiem — odmawiam zapisu przez link",
                ));
            }
            if !meta.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "plik wyjściowy nie jest zwykłym plikiem",
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        // O_NOFOLLOW: zamyka wyścig symlink_metadata -> open.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        opts.custom_flags(0o400_000 | 0o4000); // O_NOFOLLOW|O_NONBLOCK
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        opts.custom_flags(0x0100 | 0o4000); // O_NOFOLLOW|O_NONBLOCK
    }
    let mut file = opts.open(path)?;
    file.write_all(contents.as_bytes())?;
    file.flush()
}

/// Punkt wejścia programów język2język.
pub fn run_pair(name: &str, from: Language, to: Language) -> ExitCode {
    // args_os, nie args: nie-UTF8 nazwa pliku nie może panikować.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    run_pair_args_os(name, from, to, &args)
}

pub fn run_pair_args(name: &str, from: Language, to: Language, args: &[String]) -> ExitCode {
    let os: Vec<OsString> = args.iter().map(OsString::from).collect();
    run_pair_args_os(name, from, to, &os)
}

fn starts_with_dash(arg: &OsStr) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = arg.as_bytes();
        bytes.len() > 1 && bytes[0] == b'-'
    }
    #[cfg(not(unix))]
    {
        arg.to_str()
            .is_some_and(|s| s.len() > 1 && s.starts_with('-'))
    }
}

pub fn run_pair_args_os(name: &str, from: Language, to: Language, args: &[OsString]) -> ExitCode {
    let mut input: Option<PathBuf> = None;
    let mut seen_input = false;
    let mut output: Option<PathBuf> = None;
    let mut seen_output = false;
    let mut run = false;
    let mut run_args: Vec<OsString> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].to_str() {
            Some("--help" | "-h") => return write_stdout(&help(name, from, to)),
            Some("--version" | "-V") => return write_stdout(&format!("{name} {VERSION}\n")),
            Some("--run") => run = true,
            Some("--") => {
                run_args.extend_from_slice(&args[i + 1..]);
                break;
            }
            Some("-o" | "--output") => {
                i += 1;
                match args.get(i) {
                    // `-o -` to stdout (konwencja), nie plik o nazwie "-".
                    Some(path) => {
                        seen_output = true;
                        output = (path.to_str() != Some("-")).then(|| PathBuf::from(path));
                    }
                    None => {
                        err_line(&format!("{name}: -o wymaga nazwy pliku"));
                        return ExitCode::from(2);
                    }
                }
            }
            Some("-") => {
                if seen_input {
                    err_line(&format!(
                        "{name}: za dużo plików wejściowych (zobacz --help)"
                    ));
                    return ExitCode::from(2);
                }
                seen_input = true;
            }
            _ if starts_with_dash(&args[i]) => {
                err_line(&format!(
                    "{name}: nieznana opcja {} (zobacz --help)",
                    args[i].to_string_lossy()
                ));
                return ExitCode::from(2);
            }
            _ => {
                if seen_input {
                    err_line(&format!(
                        "{name}: za dużo plików wejściowych (zobacz --help)"
                    ));
                    return ExitCode::from(2);
                }
                seen_input = true;
                input = Some(PathBuf::from(&args[i]));
            }
        }
        i += 1;
    }
    if run && seen_output {
        err_line(&format!("{name}: --run i -o wykluczają się"));
        return ExitCode::from(2);
    }
    if !run && !run_args.is_empty() {
        err_line(&format!(
            "{name}: argumenty po -- mają sens tylko z --run (zobacz --help)"
        ));
        return ExitCode::from(2);
    }

    let source = match read_source(input.as_deref()) {
        Ok(text) => text,
        Err(e) => {
            let where_ = input
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "stdin".to_string());
            err_line(&format!("{name}: nie mogę przeczytać {where_}: {e}"));
            return ExitCode::FAILURE;
        }
    };

    // MOULD z pliku: import/use rozwiązuje względem katalogu pliku.
    let translated = match (from, &input) {
        (Language::Mould, Some(path)) => {
            let base = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            crate::translate_mould_at(&source, &base, to)
        }
        _ => translate(&source, from, to),
    };
    let result = match translated {
        Ok(result) => result,
        Err(e) => {
            err_line(&format!("{name}: {from} -> {to}: {e}"));
            return ExitCode::FAILURE;
        }
    };

    if run {
        return run_translated(name, to, &result, &run_args);
    }
    match output {
        Some(path) => match write_output(&path, &result) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                err_line(&format!("{name}: nie mogę zapisać {}: {e}", path.display()));
                ExitCode::FAILURE
            }
        },
        None => write_stdout(&result),
    }
}

/// Katalog tymczasowy kasowany przy Drop (też na ścieżkach błędów).
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        // remove_dir_all nie podąża za symlinkami w środku — kasuje link,
        // nie cel (program z --run i tak działa z prawami użytkownika).
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn random_suffix() -> String {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 8];
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut buf).is_ok() {
                return buf.iter().map(|b| format!("{b:02x}")).collect();
            }
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

/// Prywatny katalog tymczasowy: losowa nazwa (nie do przewidzenia/
/// podstawienia symlinkiem) tworzona atomowo z prawami 0700 —
/// bez okna 0755 między create_dir a chmod.
fn private_temp_dir() -> std::io::Result<TempDir> {
    let base = std::env::temp_dir();
    for _ in 0..16 {
        let dir = base.join(format!("translations-{}", random_suffix()));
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
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "nie mogę utworzyć unikalnego katalogu tymczasowego",
    ))
}

/// Rozwiązuje program z PATH, biorąc pod uwagę tylko bezwzględne
/// wpisy: pusty wpis i `.` (bieżący katalog) są pomijane, żeby
/// podstawiona w katalogu roboczym binarka `python3`/`cc` nie została
/// uruchomiona przy `--run` (też automatycznym z ZLOM-a).
fn resolve_program(program: &str) -> Option<PathBuf> {
    resolve_in_path(program, std::env::var_os("PATH"))
}

fn resolve_in_path(program: &str, path_var: Option<OsString>) -> Option<PathBuf> {
    if program.contains('/') {
        let p = PathBuf::from(program);
        return is_executable(&p).then_some(p);
    }
    let path_var = path_var.unwrap_or_else(|| OsString::from("/usr/local/bin:/usr/bin:/bin"));
    for dir in std::env::split_paths(&path_var) {
        if !dir.is_absolute() {
            continue;
        }
        // Windows: programy w PATH mają .exe (python3.exe itd.).
        for name in [program.to_string(), format!("{program}.exe")] {
            let candidate = dir.join(&name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        }
        _ => false,
    }
}

/// Uruchamia program bez shella: argumenty idą jako argv, więc nazwa
/// pliku/argument z `;`, `$()` itd. nie jest interpretowana.
fn run_command(name: &str, program: &str, args: &[OsString]) -> i32 {
    let Some(path) = resolve_program(program) else {
        err_line(&format!(
            "{name}: --run wymaga programu {program}, którego nie ma w PATH"
        ));
        return 1;
    };
    // Sekrety SWAPSRV nie przechodzą do kompilowanego/uruchamianego
    // kodu (env_get/exec w programie ich nie zobaczą).
    match Command::new(&path)
        .args(args)
        .env_remove("SWAPSRV_TOKEN")
        .env_remove("SWAPSRV_SIGN_KEY")
        .status()
    {
        Ok(status) => match status.code() {
            Some(code) => code.clamp(0, 255),
            None => {
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    status
                        .signal()
                        .map(|s| (128 + s).clamp(0, 255))
                        .unwrap_or(1)
                }
                #[cfg(not(unix))]
                {
                    1
                }
            }
        },
        Err(e) => {
            err_line(&format!("{name}: nie mogę uruchomić {program}: {e}"));
            1
        }
    }
}

/// Tłumaczenie już wykonane; uruchamia wynik w języku docelowym.
/// UWAGA: to wykonanie kodu z prawami użytkownika, nie sandbox —
/// `--run` na niezaufanym źródle jest jak uruchomienie go wprost.
pub fn run_translated(name: &str, to: Language, code: &str, run_args: &[OsString]) -> ExitCode {
    if to == Language::Kotlin {
        err_line(&format!(
            "{name}: --run dla Kotlina nie jest obsługiwane (brak zakładanego kotlinc); \
             przetłumacz do pliku i skompiluj ręcznie"
        ));
        return ExitCode::FAILURE;
    }
    let dir = match private_temp_dir() {
        Ok(dir) => dir,
        Err(e) => {
            err_line(&format!(
                "{name}: nie mogę utworzyć katalogu tymczasowego: {e}"
            ));
            return ExitCode::FAILURE;
        }
    };
    let code_path = dir.0.join(format!("program.{}", to.extension()));
    // create_new + 0600: plik kodu nie jest czytelny dla innych,
    // a istniejąca ścieżka nie zostanie nadpisana.
    let write_code = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&code_path)?;
        file.write_all(code.as_bytes())?;
        file.flush()
    })();
    if let Err(e) = write_code {
        err_line(&format!(
            "{name}: nie mogę zapisać {}: {e}",
            code_path.display()
        ));
        return ExitCode::FAILURE;
    }
    let code_arg: OsString = code_path.clone().into_os_string();
    let exit = match to {
        Language::Python => run_command(name, "python3", &with_args(&code_arg, run_args)),
        Language::JavaScript => run_command(name, "node", &with_args(&code_arg, run_args)),
        Language::Ruby => run_command(name, "ruby", &with_args(&code_arg, run_args)),
        Language::Rust | Language::C | Language::Cpp => {
            let compiler = match to {
                Language::Rust => "rustc",
                Language::C => "cc",
                _ => "c++",
            };
            let bin = dir.0.join(if cfg!(windows) {
                "program.exe"
            } else {
                "program"
            });
            let bin_arg: OsString = bin.clone().into_os_string();
            let compiled = run_command(
                name,
                compiler,
                &[code_arg, OsString::from("-o"), bin_arg.clone()],
            );
            if compiled == 0 {
                // Ścieżka bezwzględna z katalogu 0700 — nie z PATH/cwd.
                run_command(name, &bin.to_string_lossy(), run_args)
            } else {
                compiled
            }
        }
        Language::Mould => {
            // Argumenty programu też dla MOULD (wcześniej gubione):
            // mouldc run plik -- argumenty...
            let mut args = vec![
                OsString::from("run"),
                code_arg.clone(),
                OsString::from("--"),
            ];
            args.extend_from_slice(run_args);
            run_command(name, "mouldc", &args)
        }
        Language::Kotlin => unreachable!("kotlin handled above"),
    };
    // dir kasuje się w Drop.
    ExitCode::from(exit.clamp(0, 255) as u8)
}

fn with_args(file: &OsStr, args: &[OsString]) -> Vec<OsString> {
    let mut all = vec![file.to_os_string()];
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

    #[test]
    fn sanitize_terminal_strips_escapes() {
        assert_eq!(sanitize_terminal("a\x1b[31mb\rc\nd"), "a?[31mb?c?d");
        assert_eq!(sanitize_terminal("x\u{2028}y"), "x?y");
    }

    #[cfg(unix)]
    #[test]
    fn temp_dir_is_private_and_unique() {
        use std::os::unix::fs::PermissionsExt;
        let a = private_temp_dir().unwrap();
        let b = private_temp_dir().unwrap();
        assert_ne!(a.0, b.0);
        for d in [&a, &b] {
            let mode = std::fs::metadata(&d.0).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", d.0.display());
        }
        let path = a.0.clone();
        drop(a);
        assert!(!path.exists(), "TempDir kasuje się w Drop");
    }

    #[cfg(unix)]
    #[test]
    fn write_output_refuses_symlink_and_fifo() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_temp_dir().unwrap();
        let victim = dir.0.join("victim");
        std::fs::write(&victim, "ORIGINAL").unwrap();
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        assert!(write_output(&link, "PWNED").is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "ORIGINAL");

        let fifo = dir.0.join("fifo");
        let status = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(status.success());
        assert!(
            write_output(&fifo, "x").is_err(),
            "FIFO nie może zawiesić zapisu"
        );
        assert!(
            read_source(Some(&fifo)).is_err(),
            "FIFO nie może zawiesić odczytu"
        );

        let out = dir.0.join("out.py");
        write_output(&out, "print(1)\n").unwrap();
        let mode = std::fs::metadata(&out).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        write_output(&out, "print(2)\n").unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "print(2)\n");
    }

    #[test]
    fn read_source_rejects_oversized_file() {
        let dir = private_temp_dir().unwrap();
        let big = dir.0.join("big.py");
        std::fs::write(&big, " ".repeat(MAX_SOURCE_BYTES + 1)).unwrap();
        assert!(read_source(Some(&big)).is_err());
        let small = dir.0.join("small.py");
        std::fs::write(&small, "print(1)\n").unwrap();
        assert_eq!(read_source(Some(&small)).unwrap(), "print(1)\n");
    }

    #[test]
    fn resolve_skips_relative_path_entries() {
        assert!(resolve_in_path("sh", Some(OsString::from(".:/nonexistent"))).is_none());
        assert!(resolve_in_path("sh", Some(OsString::from(":/nonexistent"))).is_none());
        let found = resolve_in_path("sh", Some(OsString::from("/bin:/usr/bin")));
        assert!(found.is_some_and(|p| p.is_absolute()));
    }
}
