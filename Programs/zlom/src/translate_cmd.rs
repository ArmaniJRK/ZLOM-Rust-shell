//! Builtin `translate`: tłumaczenie kodu między językami przez
//! własny crate `translations` z tego repozytorium (path dependency
//! `../../Translations` — budowanie zlom wymaga katalogu Translations/).
//!
//! Użycie:
//!   translate [--from JĘZYK] [--to JĘZYK] [-o PLIK] [plik]
//!   translate --run plik.py [argumenty...]
//!
//! Bez pliku czyta stdin (wtedy --from jest wymagane). Język źródłowy
//! wykrywany z rozszerzenia, docelowy domyślnie rust.
//! `--run` tłumaczy do Rusta, kompiluje rustc-em w prywatnym katalogu
//! tymczasowym (0700, nieprzewidywalna nazwa, pliki O_EXCL 0600),
//! uruchamia z argumentami i propaguje kod wyjścia. UWAGA: przetłumaczony
//! kod działa z uprawnieniami użytkownika — to nie jest piaskownica.

use crate::shell::Shell;
use std::io::Write;
use std::path::{Path, PathBuf};
use translations::Language;

pub const HELP: &str = "\
translate — tłumacz kodu (Rust/Python/Kotlin/JavaScript/C/C++/Ruby)

Użycie:
  translate [--from JĘZYK] [--to JĘZYK] [-o PLIK] [plik]
  translate --run plik.py [argumenty...]

Bez pliku czyta stdin (wymaga --from). Język źródłowy wykrywany
z rozszerzenia (.py .rs .kt .js .c .cpp .rb), docelowy domyślnie
rust. Wynik na stdout albo do pliku -o.

--run: tłumaczy do Rusta, kompiluje rustc-em w prywatnym katalogu
tymczasowym (0700) i uruchamia, przekazując argumenty i kod wyjścia.
Uwaga: przetłumaczony kod działa z Twoimi uprawnieniami.
Kompilator: $RUSTC albo rustc z PATH.
Obsługiwany podzbiór języków: zmienne, wyrażenia, printy, if/else,
while, pętle zakresowe, funkcje — reszta daje jasny błąd.";

struct Options {
    from: Option<Language>,
    to: Option<Language>,
    output: Option<String>,
    run: bool,
    file: Option<String>,
    run_args: Vec<String>,
}

fn parse_args(args: &[String], err: &mut dyn Write) -> Result<Options, i32> {
    let mut opts = Options {
        from: None,
        to: None,
        output: None,
        run: false,
        file: None,
        run_args: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        // Po pliku w trybie --run reszta to argumenty programu.
        if opts.run && opts.file.is_some() {
            opts.run_args.extend(args[i..].iter().cloned());
            break;
        }
        match arg.as_str() {
            "--help" | "-h" => return Err(-1),
            "--run" => opts.run = true,
            "--from" | "--to" => {
                let Some(value) = args.get(i + 1) else {
                    let _ = writeln!(err, "zlom: translate: {arg} wymaga nazwy języka");
                    return Err(2);
                };
                let Some(lang) = Language::from_name(value) else {
                    let _ = writeln!(
                        err,
                        "zlom: translate: nieznany język: {value} \
                         (rust python kotlin javascript c cpp ruby)"
                    );
                    return Err(2);
                };
                if arg == "--from" {
                    opts.from = Some(lang);
                } else {
                    opts.to = Some(lang);
                }
                i += 1;
            }
            "-o" => {
                let Some(value) = args.get(i + 1) else {
                    let _ = writeln!(err, "zlom: translate: -o wymaga nazwy pliku");
                    return Err(2);
                };
                opts.output = Some(value.clone());
                i += 1;
            }
            "--" => {
                if opts.file.is_none() {
                    if let Some(next) = args.get(i + 1) {
                        opts.file = Some(next.clone());
                        i += 1;
                    }
                } else {
                    opts.run_args.extend(args[i + 1..].iter().cloned());
                    break;
                }
            }
            _ if arg.starts_with("--from=") => {
                let value = &arg["--from=".len()..];
                match Language::from_name(value) {
                    Some(lang) => opts.from = Some(lang),
                    None => {
                        let _ = writeln!(err, "zlom: translate: nieznany język: {value}");
                        return Err(2);
                    }
                }
            }
            _ if arg.starts_with("--to=") => {
                let value = &arg["--to=".len()..];
                match Language::from_name(value) {
                    Some(lang) => opts.to = Some(lang),
                    None => {
                        let _ = writeln!(err, "zlom: translate: nieznany język: {value}");
                        return Err(2);
                    }
                }
            }
            _ if arg.starts_with('-') && arg.len() > 1 && arg != "-" => {
                let _ = writeln!(
                    err,
                    "zlom: translate: nieznana opcja: {arg} (translate --help)"
                );
                return Err(2);
            }
            _ => {
                if opts.file.is_none() {
                    opts.file = Some(arg.clone());
                } else if opts.run {
                    opts.run_args.push(arg.clone());
                } else {
                    let _ = writeln!(err, "zlom: translate: za dużo argumentów: {arg}");
                    return Err(2);
                }
            }
        }
        i += 1;
    }
    Ok(opts)
}

/// Limit źródła tłumaczenia (plik i stdin): 4 MiB.
const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

fn read_capped(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > MAX_SOURCE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "plik za duży do tłumaczenia (limit 4 MiB)",
        ));
    }
    Ok(text)
}

fn read_stdin_all() -> Result<String, String> {
    // Nadmiar jest błędem: nie tłumaczymy/uruchamiamy cichego prefiksu.
    let bytes = crate::secure_io::read_capped_from(std::io::stdin(), MAX_SOURCE_BYTES as u64)
        .map_err(|e| format!("stdin: {e} (limit 4 MiB)"))?;
    String::from_utf8(bytes).map_err(|_| "stdin: źródło nie jest UTF-8".to_string())
}

/// Prywatny katalog tymczasowy 0700 o nieprzewidywalnej nazwie.
fn private_temp_dir() -> Option<PathBuf> {
    let base = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(std::env::temp_dir);
    if !base.is_absolute() {
        return None;
    }
    for _ in 0..32 {
        let suffix = crate::secure_io::random_hex(8).ok()?;
        let dir = base.join(format!("zlom-translate-{}-{suffix}", std::process::id()));
        match crate::secure_io::ensure_private_dir(&dir) {
            Ok(true) => return Some(dir),
            Ok(false) => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Zapisuje plik O_EXCL (create_new) z uprawnieniami 0600.
fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(content.as_bytes())
}

fn run_translated(
    shell: &Shell,
    rust_source: &str,
    run_args: &[String],
    err: &mut dyn Write,
) -> i32 {
    let _ = writeln!(
        err,
        "zlom: translate --run: uwaga: przetłumaczony kod uruchamia się \
         z Twoimi uprawnieniami (to nie piaskownica)"
    );
    let rustc = shell
        .get_var("RUSTC")
        .map(|s| s.to_string())
        .unwrap_or_else(|| "rustc".to_string());
    // RUSTC ze ścieżką względną (./evil) odrzucamy: tylko nazwa
    // z PATH albo ścieżka absolutna do wykonywalnego pliku.
    let rustc_path = if rustc.contains('/') || rustc.contains('\\') {
        let path = PathBuf::from(&rustc);
        (path.is_absolute() && crate::secure_io::is_executable(&path)).then_some(path)
    } else {
        crate::builtins::find_in_path(shell, &rustc)
    };
    let Some(rustc_path) = rustc_path else {
        let _ = writeln!(
            err,
            "zlom: translate --run: nie znaleziono rustc ({rustc}); \
             zainstaluj Rust albo ustaw RUSTC=/ścieżka/do/rustc"
        );
        return 127;
    };
    let Some(dir) = private_temp_dir() else {
        let _ = writeln!(
            err,
            "zlom: translate --run: nie udało się utworzyć katalogu tymczasowego"
        );
        return 1;
    };
    let cleanup = |dir: &Path| {
        let _ = std::fs::remove_dir_all(dir);
    };
    let source_path = dir.join("main.rs");
    let binary_path = dir.join(crate::os::exe_name("program"));
    if let Err(e) = write_private(&source_path, rust_source) {
        let _ = writeln!(err, "zlom: translate --run: zapis źródła: {e}");
        cleanup(&dir);
        return 1;
    }
    // Kompilacja z timeoutem 120 s i ograniczonym stderr drenowanym
    // na bieżąco (plik stderr bez limitu mógł zapełnić dysk).
    let mut compile = std::process::Command::new(&rustc_path);
    compile
        .arg("--edition=2021")
        .arg(&source_path)
        .arg("-o")
        .arg(&binary_path)
        .env_clear();
    for (key, value) in shell.child_env() {
        if !crate::config::dangerous_env_name(&key) {
            compile.env(key, value);
        }
    }
    let compiled = crate::secure_io::run_captured(
        &mut compile,
        std::time::Duration::from_secs(120),
        1024 * 1024,
    );
    match compiled {
        Ok(output) if output.timed_out => {
            let _ = writeln!(
                err,
                "zlom: translate --run: kompilacja przekroczyła 120 s, przerwana"
            );
            cleanup(&dir);
            return 124;
        }
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            let _ = writeln!(err, "zlom: translate --run: kompilacja nieudana:");
            let text = String::from_utf8_lossy(&output.stderr);
            let _ = write!(err, "{}", crate::secure_io::sanitize_display(&text));
            cleanup(&dir);
            return 1;
        }
        Err(e) => {
            let _ = writeln!(err, "zlom: translate --run: uruchomienie rustc: {e}");
            cleanup(&dir);
            return 127;
        }
    }
    let mut command = std::process::Command::new(&binary_path);
    command.args(run_args);
    command.env_clear();
    for (key, value) in shell.child_env() {
        command.env(key, value);
    }
    let status = match command.status() {
        Ok(status) => crate::exec::exit_status_code(&status),
        Err(e) => {
            let _ = writeln!(err, "zlom: translate --run: uruchomienie programu: {e}");
            126
        }
    };
    cleanup(&dir);
    status
}

pub fn cmd_translate(
    shell: &mut Shell,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let opts = match parse_args(args, err) {
        Ok(opts) => opts,
        Err(-1) => {
            let _ = writeln!(out, "{HELP}");
            return 0;
        }
        Err(code) => return code,
    };
    if opts.run && opts.output.is_some() {
        let _ = writeln!(err, "zlom: translate: --run i -o nie łączą się");
        return 2;
    }
    if opts.run && matches!(opts.to, Some(lang) if lang != Language::Rust) {
        let _ = writeln!(err, "zlom: translate: --run zawsze tłumaczy do Rusta");
        return 2;
    }
    // Źródło: plik albo stdin.
    let (source, from) = match &opts.file {
        Some(path) if path != "-" => {
            let content = match read_capped(Path::new(path)) {
                Ok(content) => content,
                Err(e) => {
                    let _ = writeln!(err, "zlom: translate: {path}: {e}");
                    return 1;
                }
            };
            let from = opts
                .from
                .or_else(|| {
                    Path::new(path)
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .and_then(Language::from_extension)
                })
                .or_else(|| shebang_language(&content));
            (content, from)
        }
        _ => {
            let content = match read_stdin_all() {
                Ok(content) => content,
                Err(e) => {
                    let _ = writeln!(err, "zlom: translate: {e}");
                    return 1;
                }
            };
            let from = opts.from.or_else(|| shebang_language(&content));
            (content, from)
        }
    };
    let Some(from) = from else {
        let _ = writeln!(
            err,
            "zlom: translate: nie wiem, z jakiego języka tłumaczyć; \
             podaj --from JĘZYK albo plik ze znanym rozszerzeniem"
        );
        return 2;
    };
    let to = if opts.run {
        Language::Rust
    } else {
        opts.to.unwrap_or(Language::Rust)
    };
    let translated = match translations::translate(&source, from, to) {
        Ok(text) => text,
        Err(e) => {
            let _ = writeln!(err, "zlom: translate: błąd tłumaczenia {from} -> {to}: {e}");
            return 1;
        }
    };
    if opts.run {
        return run_translated(shell, &translated, &opts.run_args, err);
    }
    match &opts.output {
        Some(path) => match crate::secure_io::write_private_atomic(
            Path::new(path),
            translated.as_bytes(),
            0o600,
        ) {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(err, "zlom: translate: {path}: {e}");
                1
            }
        },
        None => {
            let _ = write!(out, "{translated}");
            if !translated.ends_with('\n') {
                let _ = writeln!(out);
            }
            0
        }
    }
}

// ---------------------------------------------------------------------------
// Auto-tłumaczenie przy konflikcie języka
//
// Gdy użytkownik uruchamia bezpośrednio plik obcego języka
// (./skrypt.py, skrypt.py, zlom skrypt.py, source skrypt.py), powłoka
// sama woła odpowiednik X2rust --run: tłumaczy do Rusta, kompiluje
// rustc-em i uruchamia, zamiast kończyć błędem formatu/braku komendy.
// Wyjątek: plik z shebangiem własnego interpretera, który jest w PATH,
// uruchamia się natywnie. Wyłączenie: ZLOM_NO_AUTOTRANSLATE=1.
// ---------------------------------------------------------------------------

/// Język obcy wykrywany z rozszerzenia pliku (konflikt języka).
pub fn foreign_language(path: &str) -> Option<Language> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "py" => Language::Python,
        "rb" => Language::Ruby,
        "js" | "mjs" => Language::JavaScript,
        "kt" | "kts" => Language::Kotlin,
        "c" | "h" => Language::C,
        "cpp" | "cc" | "cxx" | "hpp" => Language::Cpp,
        "rs" => Language::Rust,
        _ => return None,
    })
}

pub fn autotranslate_enabled(shell: &Shell) -> bool {
    shell.get_var("ZLOM_NO_AUTOTRANSLATE") != Some("1")
}

/// Komenda z shebanga: (interpreter, argumenty interpretera), np.
/// `#!/usr/bin/env -S python3 -u` -> ("python3", ["-u"]),
/// `#!/bin/ruby -w` -> ("/bin/ruby", ["-w"]).
fn shebang_command(content: &str) -> Option<(String, Vec<String>)> {
    let first = content.lines().next()?;
    let rest = first.strip_prefix("#!")?.trim();
    let mut parts = rest.split_whitespace();
    let program = parts.next()?;
    let base = Path::new(program).file_name()?.to_str()?;
    if base == "env" {
        // #!/usr/bin/env [-S] [-i] [NAZWA=wartość...] program [args]
        let mut iter = parts.peekable();
        while let Some(part) = iter.peek() {
            if part.starts_with('-') || part.contains('=') {
                iter.next();
            } else {
                break;
            }
        }
        let program = iter.next()?;
        Some((program.to_string(), iter.map(|p| p.to_string()).collect()))
    } else {
        Some((program.to_string(), parts.map(|p| p.to_string()).collect()))
    }
}

/// Interpreter z shebanga (basename), np. `#!/usr/bin/env python3`.
fn shebang_interpreter(content: &str) -> Option<String> {
    shebang_command(content).map(|(program, _)| program)
}

/// Czy interpreter jest powłoką (wtedy plik wykonuje się normalnie,
/// bez auto-tłumaczenia).
fn is_shell_interpreter(base: &str) -> bool {
    matches!(
        base,
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "ash" | "zlom" | "fish" | "csh" | "tcsh"
    )
}

/// Język obcy wykrywany z shebanga (python3, ruby, node, kotlin...),
/// niezależnie od rozszerzenia pliku.
pub fn shebang_language(content: &str) -> Option<Language> {
    let interp = shebang_interpreter(content)?;
    let base = Path::new(&interp)
        .file_name()?
        .to_str()?
        .to_ascii_lowercase();
    if base.starts_with("python") {
        Some(Language::Python)
    } else if base.starts_with("ruby") {
        Some(Language::Ruby)
    } else if matches!(base.as_str(), "node" | "nodejs" | "deno" | "bun") {
        Some(Language::JavaScript)
    } else if base.starts_with("kotlin") {
        Some(Language::Kotlin)
    } else if base == "tcc" {
        // #!/usr/bin/tcc -run — jedyny praktyczny shebang dla C.
        Some(Language::C)
    } else if base == "rust-script" || base.starts_with("cargo") {
        Some(Language::Rust)
    } else {
        None
    }
}

/// Czy treść ma shebang obcego (nie-powłokowego) interpretera —
/// też takiego, którego języka nie tłumaczymy (perl, php...).
pub fn foreign_shebang(content: &str) -> bool {
    match shebang_interpreter(content) {
        Some(interp) => {
            let base = Path::new(&interp)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            !base.is_empty() && !is_shell_interpreter(&base)
        }
        None => false,
    }
}

/// Jak wyżej, ale dla pliku na dysku (source / zlom plik).
pub fn foreign_shebang_file(path: &str) -> bool {
    // Tylko początek pliku (shebang), nie cała treść.
    match crate::secure_io::read_capped(Path::new(path), 4096) {
        Ok(bytes) => foreign_shebang(&String::from_utf8_lossy(&bytes)),
        Err(_) => false,
    }
}

/// Czy shebang wskazuje interpreter tego języka obecny w PATH.
/// Zwraca (interpreter, argumenty z shebanga).
fn native_interpreter(
    shell: &Shell,
    content: &str,
    lang: Option<Language>,
) -> Option<(PathBuf, Vec<String>)> {
    let (interp, args) = shebang_command(content)?;
    let base = Path::new(&interp)
        .file_name()?
        .to_str()?
        .to_ascii_lowercase();
    if is_shell_interpreter(&base) {
        return None;
    }
    // Gdy język znamy z rozszerzenia, interpreter musi do niego pasować
    // (plik .py z shebangiem ruby tłumaczymy jako Pythona, jak dotąd).
    // Gdy języka nie znamy (sam shebang), każdy obecny interpreter
    // obcy uruchamia plik natywnie (perl, php, python...).
    let matches_lang = match lang {
        Some(Language::Python) => base.starts_with("python"),
        Some(Language::Ruby) => base.starts_with("ruby"),
        Some(Language::JavaScript) => {
            base == "node" || base == "nodejs" || base == "deno" || base == "bun"
        }
        Some(Language::Kotlin) => base.starts_with("kotlin"),
        Some(Language::Mould) => base.starts_with("mouldc"),
        Some(Language::C) | Some(Language::Cpp) | Some(Language::Rust) => false,
        None => true,
    };
    if !matches_lang {
        return None;
    }
    if interp.contains('/') {
        // Interpreter ze ścieżką: tylko absolutna i wykonywalna
        // (#!./evil nie uruchamia programu z cwd).
        let path = PathBuf::from(&interp);
        if path.is_absolute() && crate::secure_io::is_executable(&path) {
            return Some((path, args));
        }
        return None;
    }
    crate::builtins::find_in_path(shell, &interp).map(|path| (path, args))
}

fn strip_shebang(content: &str) -> &str {
    if content.starts_with("#!") {
        match content.find('\n') {
            Some(pos) => &content[pos + 1..],
            None => "",
        }
    } else {
        content
    }
}

/// Próbuje wykonać plik obcego języka automatycznie. Zwraca Some(kod),
/// gdy `name` to istniejący plik (w bieżącym katalogu albo w PATH)
/// ze znanym rozszerzeniem albo obcym shebangiem; None, gdy to
/// zwykła komenda (wołający idzie normalną ścieżką).
///
/// Kolejność: shebang powłoki = normalne wykonanie; interpreter
/// z shebanga obecny w PATH = natywnie (z argumentami shebanga);
/// inaczej auto-tłumaczenie X2rust --run dla znanych języków;
/// nieznany obcy interpreter bez binarki = jasny błąd 126 zamiast
/// parsowania obcego kodu jako powłoki.
pub fn try_auto_run(
    shell: &mut Shell,
    name: &str,
    args: &[String],
    err: &mut dyn Write,
) -> Option<i32> {
    try_auto_run_inner(shell, name, args, err, false)
}

/// Jak [`try_auto_run`], ale w pozycji komendy: goła nazwa bez
/// obcego rozszerzenia, której plik leży tylko w cwd i nie jest
/// wykonywalny, NIE przesłania komendy z PATH (nie-wykonywalny
/// `ls` z shebangiem python w cwd nie przechwytuje `ls`).
/// `skrypt.py` bez ./ nadal działa świadomie.
pub fn try_auto_run_command(
    shell: &mut Shell,
    name: &str,
    args: &[String],
    err: &mut dyn Write,
) -> Option<i32> {
    try_auto_run_inner(shell, name, args, err, true)
}

fn try_auto_run_inner(
    shell: &mut Shell,
    name: &str,
    args: &[String],
    err: &mut dyn Write,
    command_position: bool,
) -> Option<i32> {
    // Rozwiąż plik: ścieżka wprost, plik w bieżącym katalogu
    // (skrypt.py bez ./ działa świadomie), albo skrypt w PATH.
    let resolved: String = if Path::new(name).is_file() {
        if command_position
            && !name.contains('/')
            && foreign_language(name).is_none()
            && !crate::builtins::is_executable(Path::new(name))
        {
            // Sam shebang w cwd bez bitu wykonywalności: zwykła
            // komenda (PATH/127), nie auto-uruchomienie.
            return None;
        }
        name.to_string()
    } else if !name.contains('/') {
        crate::builtins::find_in_path(shell, name)?
            .to_string_lossy()
            .to_string()
    } else {
        return None;
    };
    let content = match read_capped(Path::new(&resolved)) {
        Ok(content) => content,
        Err(e) => {
            if foreign_language(&resolved).is_some() {
                let _ = writeln!(err, "zlom: {name}: {e}");
                return Some(1);
            }
            return None;
        }
    };
    // MOULD: ./skrypt.mould kompilowany mouldc -> Rust -> uruchomienie.
    if Path::new(&resolved).extension().and_then(|e| e.to_str()) == Some("mould") {
        if !autotranslate_enabled(shell) {
            let _ = writeln!(err, "zlom: {name}: plik MOULD; auto-uruchomienie wyłączone (ZLOM_NO_AUTOTRANSLATE=1); uruchom: mouldc run {name}");
            return Some(126);
        }
        let _ = writeln!(err, "zlom: {name}: plik MOULD — mouldc run");
        return Some(match mould::compile_to_rust(&content) {
            Ok(rust) => run_translated(shell, &rust, args, err),
            Err(e) => {
                let _ = writeln!(err, "zlom: {name}: błąd MOULD: {e}");
                1
            }
        });
    }
    let lang = foreign_language(&resolved).or_else(|| shebang_language(&content));
    if lang.is_none() && !foreign_shebang(&content) {
        return None;
    }
    // Shebang własnego interpretera obecnego w PATH: natywnie.
    // (ZLOM_NO_AUTOTRANSLATE wyłącza tłumaczenie, nie natywne
    // uruchomienie interpretera z shebanga.)
    if let Some((interp, interp_args)) = native_interpreter(shell, &content, lang) {
        let script = std::fs::canonicalize(&resolved).unwrap_or_else(|_| PathBuf::from(&resolved));
        let mut command = std::process::Command::new(&interp);
        command.args(&interp_args).arg(&script).args(args);
        command.env_clear();
        for (key, value) in shell.child_env() {
            command.env(key, value);
        }
        return Some(match command.status() {
            Ok(status) => crate::exec::exit_status_code(&status),
            Err(e) => {
                let _ = writeln!(err, "zlom: {name}: uruchomienie {}: {e}", interp.display());
                126
            }
        });
    }
    let Some(lang) = lang else {
        // Obcy shebang, interpretera brak i języka nie tłumaczymy.
        let interp = shebang_interpreter(&content).unwrap_or_default();
        let _ = writeln!(
            err,
            "zlom: {name}: interpreter z shebanga ({interp}) nie jest dostępny w PATH; \
             zainstaluj go albo uruchom plik ręcznie właściwym interpreterem"
        );
        return Some(126);
    };
    let short = translations::cli::short_name(lang);
    if !autotranslate_enabled(shell) {
        let _ = writeln!(
            err,
            "zlom: {name}: plik {lang}; auto-tłumaczenie wyłączone \
             (ZLOM_NO_AUTOTRANSLATE=1); uruchom ręcznie: {short}2rust --run {name}"
        );
        return Some(126);
    }
    // Konflikt języka: automatycznie X2rust --run.
    let _ = writeln!(
        err,
        "zlom: {name}: plik {lang} — auto-tłumaczenie {short}2rust --run \
         (wyłącz: ZLOM_NO_AUTOTRANSLATE=1)"
    );
    let rust_source = if lang == Language::Rust {
        strip_shebang(&content).to_string()
    } else {
        match translations::translate(strip_shebang(&content), lang, Language::Rust) {
            Ok(text) => text,
            Err(e) => {
                let _ = writeln!(err, "zlom: {name}: błąd tłumaczenia {lang} -> rust: {e}");
                return Some(1);
            }
        }
    };
    Some(run_translated(shell, &rust_source, args, err))
}

/// Podpowiedź przy nieznalezionej komendzie: plik o tej nazwie
/// z obcym rozszerzeniem w bieżącym katalogu albo w PATH.
pub fn not_found_hint(shell: &Shell, name: &str) -> Option<String> {
    if name.contains('/') {
        return None;
    }
    let exts = [
        "mould", "py", "rb", "js", "mjs", "kt", "kts", "c", "cpp", "cc", "cxx",
    ];
    let mut dirs: Vec<PathBuf> = vec![PathBuf::from(".")];
    if let Some(path) = shell.get_var("PATH") {
        dirs.extend(
            crate::os::split_path_list(path)
                .into_iter()
                .filter(|d| crate::os::path_entry_is_absolute(d))
                .map(PathBuf::from),
        );
    }
    for dir in dirs {
        for ext in exts {
            let candidate = dir.join(format!("{name}.{ext}"));
            if candidate.is_file() {
                if ext == "mould" {
                    return Some(format!(
                        "zlom: podpowiedź: istnieje {}; uruchom ./{} albo mouldc run {}",
                        candidate.display(),
                        candidate.file_name()?.to_string_lossy(),
                        candidate.display()
                    ));
                }
                let lang = foreign_language(&candidate.to_string_lossy())?;
                let short = translations::cli::short_name(lang);
                return Some(format!(
                    "zlom: podpowiedź: istnieje {}; uruchom ./{} albo {short}2rust --run {}",
                    candidate.display(),
                    candidate.file_name()?.to_string_lossy(),
                    candidate.display()
                ));
            }
        }
    }
    None
}

#[cfg(test)]
mod auto_tests {
    use super::*;

    #[test]
    fn foreign_extensions() {
        assert_eq!(foreign_language("skrypt.py"), Some(Language::Python));
        assert_eq!(foreign_language("./a/b.rb"), Some(Language::Ruby));
        assert_eq!(foreign_language("x.js"), Some(Language::JavaScript));
        assert_eq!(foreign_language("x.kt"), Some(Language::Kotlin));
        assert_eq!(foreign_language("x.cpp"), Some(Language::Cpp));
        assert_eq!(foreign_language("x.cc"), Some(Language::Cpp));
        assert_eq!(foreign_language("skrypt.zlom"), None);
        assert_eq!(foreign_language("Makefile"), None);
    }

    #[test]
    fn shebang_language_detection() {
        assert_eq!(
            shebang_language("#!/usr/bin/env python3\nprint(1)\n"),
            Some(Language::Python)
        );
        assert_eq!(
            shebang_language("#!/usr/bin/env -S ruby -w\nputs 1\n"),
            Some(Language::Ruby)
        );
        assert_eq!(shebang_language("#!/bin/bash\necho hi\n"), None);
        assert!(foreign_shebang("#!/usr/bin/env perl\nprint 1\n"));
        assert!(!foreign_shebang("#!/bin/sh\necho hi\n"));
        assert!(!foreign_shebang("echo hi\n"));
        assert_eq!(
            shebang_command("#!/usr/bin/env -S python3 -u\n"),
            Some(("python3".to_string(), vec!["-u".to_string()]))
        );
    }

    #[test]
    fn shebang_parsing() {
        assert_eq!(
            shebang_interpreter("#!/usr/bin/env python3\nprint(1)\n").as_deref(),
            Some("python3")
        );
        assert_eq!(
            shebang_interpreter("#!/bin/ruby\nputs 1\n").as_deref(),
            Some("/bin/ruby")
        );
        assert_eq!(shebang_interpreter("print(1)\n"), None);
        assert_eq!(strip_shebang("#!/bin/x\nprint(1)\n"), "print(1)\n");
    }
}
