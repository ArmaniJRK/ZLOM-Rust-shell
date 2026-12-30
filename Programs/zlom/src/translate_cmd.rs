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
                let _ = writeln!(err, "zlom: translate: nieznana opcja: {arg} (translate --help)");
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

fn read_stdin_all() -> String {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = crate::sys::read_chunk(0, &mut buf);
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&bytes).to_string()
}

/// Prywatny katalog tymczasowy 0700 o nieprzewidywalnej nazwie.
fn private_temp_dir() -> Option<PathBuf> {
    let base = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    // Losowość z /dev/urandom, fallback czas+pid.
    let mut random = [0u8; 8];
    let got_random = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| {
            use std::io::Read;
            f.read_exact(&mut random)
        })
        .is_ok();
    let seed = if got_random {
        u64::from_ne_bytes(random)
    } else {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            ^ (std::process::id() as u64) << 32
    };
    for attempt in 0..32u64 {
        let dir = base.join(format!(
            "zlom-translate-{}-{:016x}",
            std::process::id(),
            seed.wrapping_add(attempt.wrapping_mul(0x9e3779b97f4a7c15))
        ));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        if builder.create(&dir).is_ok() {
            return Some(dir);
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
    if crate::builtins::find_in_path(shell, &rustc).is_none() && !Path::new(&rustc).exists() {
        let _ = writeln!(
            err,
            "zlom: translate --run: nie znaleziono rustc ({rustc}); \
             zainstaluj Rust albo ustaw RUSTC=/ścieżka/do/rustc"
        );
        return 127;
    }
    let Some(dir) = private_temp_dir() else {
        let _ = writeln!(err, "zlom: translate --run: nie udało się utworzyć katalogu tymczasowego");
        return 1;
    };
    let cleanup = |dir: &Path| {
        let _ = std::fs::remove_dir_all(dir);
    };
    let source_path = dir.join("main.rs");
    let binary_path = dir.join("program");
    if let Err(e) = write_private(&source_path, rust_source) {
        let _ = writeln!(err, "zlom: translate --run: zapis źródła: {e}");
        cleanup(&dir);
        return 1;
    }
    let compile = std::process::Command::new(&rustc)
        .arg("--edition=2021")
        .arg(&source_path)
        .arg("-o")
        .arg(&binary_path)
        .output();
    match compile {
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            let _ = writeln!(err, "zlom: translate --run: kompilacja nieudana:");
            let _ = err.write_all(&output.stderr);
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
            let content = match std::fs::read_to_string(path) {
                Ok(content) => content,
                Err(e) => {
                    let _ = writeln!(err, "zlom: translate: {path}: {e}");
                    return 1;
                }
            };
            let from = opts.from.or_else(|| {
                Path::new(path)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .and_then(Language::from_extension)
            });
            (content, from)
        }
        _ => (read_stdin_all(), opts.from),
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
        Some(path) => match std::fs::write(path, &translated) {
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

/// Interpreter z shebanga (basename), np. `#!/usr/bin/env python3`.
fn shebang_interpreter(content: &str) -> Option<String> {
    let first = content.lines().next()?;
    let rest = first.strip_prefix("#!")?.trim();
    let mut parts = rest.split_whitespace();
    let program = parts.next()?;
    let base = Path::new(program).file_name()?.to_str()?;
    if base == "env" {
        // #!/usr/bin/env [-S] python3 ...
        for part in parts {
            if !part.starts_with('-') {
                return Some(part.to_string());
            }
        }
        None
    } else {
        Some(program.to_string())
    }
}

/// Czy shebang wskazuje interpreter tego języka obecny w PATH.
fn native_interpreter(shell: &Shell, content: &str, lang: Language) -> Option<String> {
    let interp = shebang_interpreter(content)?;
    let base = Path::new(&interp).file_name()?.to_str()?.to_ascii_lowercase();
    let matches_lang = match lang {
        Language::Python => base.starts_with("python"),
        Language::Ruby => base.starts_with("ruby"),
        Language::JavaScript => base == "node" || base == "nodejs" || base == "deno" || base == "bun",
        Language::Kotlin => base.starts_with("kotlin"),
        Language::C | Language::Cpp | Language::Rust => false,
    };
    if !matches_lang {
        return None;
    }
    if interp.contains('/') {
        if Path::new(&interp).exists() {
            return Some(interp);
        }
        return None;
    }
    crate::builtins::find_in_path(shell, &interp).map(|_| interp)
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
/// gdy `name` to istniejący plik ze znanym rozszerzeniem; None, gdy to
/// zwykła komenda (wołający idzie normalną ścieżką).
pub fn try_auto_run(
    shell: &mut Shell,
    name: &str,
    args: &[String],
    err: &mut dyn Write,
) -> Option<i32> {
    let lang = foreign_language(name)?;
    if !Path::new(name).is_file() {
        return None;
    }
    let short = translations::cli::short_name(lang);
    if !autotranslate_enabled(shell) {
        let _ = writeln!(
            err,
            "zlom: {name}: plik {lang}; auto-tłumaczenie wyłączone \
             (ZLOM_NO_AUTOTRANSLATE=1); uruchom ręcznie: {short}2rust --run {name}"
        );
        return Some(126);
    }
    let content = match std::fs::read_to_string(name) {
        Ok(content) => content,
        Err(e) => {
            let _ = writeln!(err, "zlom: {name}: {e}");
            return Some(126);
        }
    };
    // Shebang własnego interpretera obecnego w PATH: natywnie.
    if let Some(interp) = native_interpreter(shell, &content, lang) {
        let mut command = std::process::Command::new(&interp);
        command.arg(name).args(args);
        command.env_clear();
        for (key, value) in shell.child_env() {
            command.env(key, value);
        }
        return Some(match command.status() {
            Ok(status) => crate::exec::exit_status_code(&status),
            Err(e) => {
                let _ = writeln!(err, "zlom: {name}: uruchomienie {interp}: {e}");
                126
            }
        });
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
    let exts = ["py", "rb", "js", "kt", "c", "cpp"];
    let mut dirs: Vec<PathBuf> = vec![PathBuf::from(".")];
    if let Some(path) = shell.get_var("PATH") {
        dirs.extend(path.split(':').filter(|d| !d.is_empty() && *d != ".").map(PathBuf::from));
    }
    for dir in dirs {
        for ext in exts {
            let candidate = dir.join(format!("{name}.{ext}"));
            if candidate.is_file() {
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
