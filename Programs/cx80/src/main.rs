//! cx80 — CX80, język x11: kuma wszystko, pisze wszystko.
//! Jeden program ze składnią wymieszaną między 8 językami ZLOM,
//! pilnowany przez zlom-ai.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cx80::{
    guard_watch, init_project, lang_label, pack_package, report_json, report_text, syntax,
    unpack_pack, verify_pack, CoreLanguage, Engine, Verdict, TAGLINE, VERSION,
};

const HELP: &str = "\
cx80 — CX80, język x11: kuma wszystko, pisze wszystko
Silnik z 11 rdzeniami języków (cx80 cores / cx80 engine).

Jeden program ze składnią wymieszaną między 11 językami
(rust, mould, python, kotlin, node, c, cpp, ruby, go, java, php), jedna przestrzeń
nazw: zmienna z Pythona widoczna w linii Rusta/MOULD/Ruby/Node,
funkcja z jednej składni wywoływalna inną (def dodaj(a, b): potem
dodaj[1, 2]). Nawiasy () i [] wymienne, bloki {} / wcięcia / end,
komentarze #, //, /* */, średniki opcjonalne. Strażnik: zlom-ai.
Skrypty język2język Translations (py2rust, rust2mould, ...) oraz
translate zostają bez zmian — CX80 dokłada się obok nich.

UŻYCIE:
  cx80 init NAZWA [--force]        projekt: moduły 11 języków + przyklad.cx80
  cx80 check [sciezka] [--json] [--require-ai]
                                   strażnik zlom-ai: audyt + mapa składni
                                   (alias: sprawdz, guard, pilnuj)
  cx80 guard [sciezka] [--watch] [--interval SEK] [--once]
                       [--json] [--require-ai]
                                   strażnik; --watch audytuje po zmianach,
                                   log ~/.cx80/guard.log
  cx80 syntax [sciezka]            mapa składni: linia -> język/składnia
                                   (alias: skladnia)
  cx80 build [sciezka] [-o katalog]
                                   jeden binarny program w build/
                                   (alias: zbuduj)
  cx80 run [sciezka] [--force] [-- argumenty...]
                                   check (BLOCK zatrzymuje) + build + run
                                   (alias: uruchom); stdin idzie do input()
  cx80 emit <jezyk> [sciezka]      cały program czystą składnią języka
                                   (rust, mould, python, kotlin, node, c,
                                   cpp, ruby, go, java, php)
  cx80 translate-all <jezyk> [sciezka] -o katalog
                                   emit do pliku <nazwa>.<ext> w katalogu
  cx80 pack [sciezka] -o plik.cx80.rdza
                                   jeden plik ze wszystkimi językami
                                   (alias: spakuj)
  cx80 unpack plik.cx80.rdza [katalog] [--force]
                                   rozpakuj (alias: rozpakuj)
  cx80 verify plik.cx80.rdza       sumy SHA-256 i spójność (alias: zweryfikuj)
  cx80 list [sciezka]              moduły pakietu (alias: lista)
  cx80 languages                   11 języków CX80 (alias: jezyki)
  cx80 index [--json]              index programów/modułów SWAPSRV
                                   (autostart serwera przy starcie;
                                   SWAPSRV_AUTOSTART=0 wyłącza)
  cx80 cores [--json]              11 rdzeni silnika CX80 (alias: rdzenie)
  cx80 core <jezyk> info           reguły rdzenia języka
  cx80 core <jezyk> check <plik>   check fragmentu rdzeniem (bez wykonywania)
  cx80 core <jezyk> emit <plik>    plik pomieszany czystą składnią rdzenia
  cx80 engine                      silnik CX80: architektura 11 rdzeni
                                   (alias: silnik)
  cx80 engine test [--json]        self-test rdzeni: parse, emit do 10
                                   pozostałych, reparse, dowód 42
  cx80 mould check|info|emit|run plik.mould
                                   rdzeń MOULD obok rdzenia Rust
  cx80 -h | --help                 ta pomoc
  cx80 --version                   wersja

ŚCIEŻKA: katalog pakietu (Cx80.rdza), plik Cx80.rdza albo pomieszany
plik .cx80 (z nagłówkami @jezyk albo bez). Domyślnie bieżący katalog.

ŚRODOWISKO:
  CX80_ZLOM_AI_BIN   ścieżka binarki strażnika zlom-ai (bez fallbacku)
  CX80_RUSTC         kompilator Rust do build/run (domyślnie rustc)

KODY WYJŚCIA:
  check/guard: 0 OK, 1 WARN, 2 BLOCK/błąd
  run: kod wyjścia programu; BLOCK przed startem = 2
  reszta: 0 sukces, 1 błąd, 2 błąd użycia
";

fn usage_err(msg: &str) -> ExitCode {
    eprintln!("cx80: {msg}\n\n{HELP}");
    ExitCode::from(2)
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("cx80: {msg}");
    ExitCode::from(1)
}

/// Rozdziela argumenty na flagi i pozycyjne; zwraca (pozycyjne, flagi).
fn split_args(args: &[String]) -> (Vec<String>, Vec<String>) {
    let mut positional = Vec::new();
    let mut flags = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "-o" || arg == "--interval" {
            flags.push(arg.clone());
            if i + 1 < args.len() {
                flags.push(args[i + 1].clone());
                i += 1;
            }
        } else if arg.starts_with('-') && arg.len() > 1 {
            flags.push(arg.clone());
        } else {
            positional.push(arg.clone());
        }
        i += 1;
    }
    (positional, flags)
}

fn flag_value(flags: &[String], name: &str) -> Option<String> {
    flags
        .iter()
        .position(|f| f == name)
        .and_then(|i| flags.get(i + 1).cloned())
}

fn has_flag(flags: &[String], name: &str) -> bool {
    flags.iter().any(|f| f == name)
}

fn path_or_dot(positional: &[String], idx: usize) -> PathBuf {
    positional
        .get(idx)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn main() -> ExitCode {
    // cx80 syntax | head nie ma panikować na broken pipe
    #[cfg(unix)]
    unsafe {
        extern "C" {
            fn signal(signum: i32, handler: usize) -> usize;
        }
        signal(13, 0);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match args.first() {
        Some(c) => c.as_str(),
        None => {
            println!("{TAGLINE}\n\n{HELP}");
            return ExitCode::SUCCESS;
        }
    };
    let rest = &args[1..];
    if rest.iter().any(|a| a == "-h" || a == "--help") && cmd != "mould" {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    cx80::swapsrv_autostart::ensure_for_args(&args, "cx80");
    let engine = Engine::new();
    match cmd {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        "--version" | "-V" | "version" => {
            println!("cx80 {VERSION} — {TAGLINE}");
            ExitCode::SUCCESS
        }
        "init" | "nowy" => {
            let (positional, flags) = split_args(rest);
            let Some(name) = positional.first() else {
                return usage_err("init wymaga nazwy projektu: cx80 init NAZWA");
            };
            match init_project(Path::new(name), has_flag(&flags, "--force")) {
                Ok(pkg_name) => {
                    println!("CX80: utworzono pakiet {pkg_name} w {name}/");
                    println!(
                        "  moduły 11 języków: {name}/src/ (jeden program, jedna przestrzeń nazw)"
                    );
                    println!("  pomieszany przykład: {name}/przyklad.cx80");
                    println!("  dalej: cx80 check {name} && cx80 run {name}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        "check" | "sprawdz" => {
            let (positional, flags) = split_args(rest);
            let path = path_or_dot(&positional, 0);
            let report = engine.check_package(&path, has_flag(&flags, "--require-ai"));
            if has_flag(&flags, "--json") {
                print!("{}", report_json(&report));
            } else {
                print!("{}", report_text(&report));
            }
            ExitCode::from(report.verdict.exit_code() as u8)
        }
        "guard" | "pilnuj" => {
            let (positional, flags) = split_args(rest);
            let path = path_or_dot(&positional, 0);
            if has_flag(&flags, "--watch") || has_flag(&flags, "--once") {
                let interval: u64 = flag_value(&flags, "--interval")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(2);
                match guard_watch(
                    &path,
                    has_flag(&flags, "--require-ai"),
                    interval,
                    has_flag(&flags, "--once"),
                    has_flag(&flags, "--json"),
                ) {
                    Ok(code) => ExitCode::from(code as u8),
                    Err(e) => fail(&e),
                }
            } else {
                let report = engine.check_package(&path, has_flag(&flags, "--require-ai"));
                if has_flag(&flags, "--json") {
                    print!("{}", report_json(&report));
                } else {
                    print!("{}", report_text(&report));
                }
                ExitCode::from(report.verdict.exit_code() as u8)
            }
        }
        "syntax" | "skladnia" => {
            let (positional, _flags) = split_args(rest);
            let path = path_or_dot(&positional, 0);
            match engine.load_package(&path) {
                Ok(pkg) => match pkg.program() {
                    Ok(program) => {
                        println!("mapa składni {} (linia: składnia — rodzaj):", pkg.name);
                        for e in &program.map {
                            let module = e
                                .module
                                .as_ref()
                                .map(|m| format!("{m}:"))
                                .unwrap_or_default();
                            println!("  {module}{}: {} — {}", e.line, e.origin, e.kind);
                        }
                        let summary = syntax::syntax_summary(&program.map);
                        let parts: Vec<String> = summary
                            .iter()
                            .map(|(origin, count)| format!("{origin} x{count}"))
                            .collect();
                        println!("składnie w programie: {}", parts.join(", "));
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(&e),
                },
                Err(e) => fail(&e),
            }
        }
        "build" | "zbuduj" => {
            let (positional, flags) = split_args(rest);
            let path = path_or_dot(&positional, 0);
            let out = flag_value(&flags, "-o").map(PathBuf::from);
            match engine.load_package(&path).and_then(|pkg| {
                let name = pkg.name.clone();
                engine
                    .build_package(&pkg, out.as_deref())
                    .map(|b| (name, b))
            }) {
                Ok((name, built)) => {
                    println!("CX80 build: {name} (jeden program, składnia x11)");
                    println!("  binarka: {}", built.binary.display());
                    println!("  rust: {}", built.rust_source.display());
                    println!("  deskryptor: {}", built.descriptor.display());
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        "run" | "uruchom" => {
            // argumenty po -- idą do programu
            let (before, program_args): (Vec<String>, Vec<String>) =
                match rest.iter().position(|a| a == "--") {
                    Some(i) => (rest[..i].to_vec(), rest[i + 1..].to_vec()),
                    None => (rest.to_vec(), Vec::new()),
                };
            let (positional, flags) = split_args(&before);
            let path = path_or_dot(&positional, 0);
            let pkg = match engine.load_package(&path) {
                Ok(pkg) => pkg,
                Err(e) => return fail(&e),
            };
            let report = engine.check_loaded(&pkg, has_flag(&flags, "--require-ai"));
            if report.verdict == Verdict::Block && !has_flag(&flags, "--force") {
                eprint!("{}", report_text(&report));
                eprintln!("cx80: strażnik zlom-ai zablokował start (BLOCK). Świadome ominięcie: cx80 run --force");
                return ExitCode::from(2);
            }
            if report.verdict == Verdict::Block {
                eprintln!("cx80: UWAGA --force omija BLOCK strażnika zlom-ai");
            }
            match engine.build_package(&pkg, None) {
                Ok(built) => match engine.run_binary(&built.binary, &program_args) {
                    Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
                    Err(e) => fail(&e),
                },
                Err(e) => fail(&e),
            }
        }
        "emit" => {
            let (positional, _flags) = split_args(rest);
            let Some(lang_word) = positional.first() else {
                return usage_err("emit wymaga języka: cx80 emit rust|python|mould|... [sciezka]");
            };
            let Some(target) = CoreLanguage::from_name(lang_word) else {
                return usage_err(&format!(
                    "nieznany język '{lang_word}' (rust, mould, python, kotlin, node, c, cpp, ruby)"
                ));
            };
            let path = path_or_dot(&positional, 1);
            match engine
                .load_package(&path)
                .and_then(|pkg| engine.emit_package(&pkg, target))
            {
                Ok(text) => {
                    print!("{text}");
                    if !text.ends_with('\n') {
                        println!();
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        "translate-all" => {
            let (positional, flags) = split_args(rest);
            let Some(lang_word) = positional.first() else {
                return usage_err("translate-all wymaga języka i -o katalog");
            };
            let Some(target) = CoreLanguage::from_name(lang_word) else {
                return usage_err(&format!("nieznany język '{lang_word}'"));
            };
            let Some(out_dir) = flag_value(&flags, "-o") else {
                return usage_err("translate-all wymaga -o katalog");
            };
            let path = path_or_dot(&positional, 1);
            let result = engine.load_package(&path).and_then(|pkg| {
                let text = engine.emit_package(&pkg, target)?;
                std::fs::create_dir_all(&out_dir).map_err(|e| format!("{out_dir}: {e}"))?;
                let file = Path::new(&out_dir).join(format!("{}.{}", pkg.name, target.extension()));
                std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
                Ok(file)
            });
            match result {
                Ok(file) => {
                    println!(
                        "CX80 translate-all {}: {}",
                        lang_label(target),
                        file.display()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        "pack" | "spakuj" => {
            let (positional, flags) = split_args(rest);
            let path = path_or_dot(&positional, 0);
            let result = engine.load_package(&path).and_then(|pkg| {
                let out = flag_value(&flags, "-o")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(format!("{}.cx80.rdza", pkg.name)));
                let count = pack_package(&pkg, &out)?;
                Ok((out, count))
            });
            match result {
                Ok((out, count)) => {
                    println!(
                        "CX80 pack: {} ({} plików, wszystkie języki naraz)",
                        out.display(),
                        count
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        "unpack" | "rozpakuj" => {
            let (positional, flags) = split_args(rest);
            let Some(file) = positional.first() else {
                return usage_err("unpack wymaga pliku .cx80.rdza");
            };
            let target = positional.get(1).map(PathBuf::from);
            match unpack_pack(
                Path::new(file),
                target.as_deref(),
                has_flag(&flags, "--force"),
            ) {
                Ok(dir) => {
                    println!("CX80 unpack: {}", dir.display());
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        "verify" | "zweryfikuj" => {
            let (positional, _flags) = split_args(rest);
            let Some(file) = positional.first() else {
                return usage_err("verify wymaga pliku .cx80.rdza");
            };
            match verify_pack(Path::new(file)) {
                Ok(errors) if errors.is_empty() => {
                    println!("CX80 verify: {file} OK (sumy SHA-256 i spójność)");
                    ExitCode::SUCCESS
                }
                Ok(errors) => {
                    for e in &errors {
                        eprintln!("cx80 verify: {e}");
                    }
                    ExitCode::from(1)
                }
                Err(e) => fail(&e),
            }
        }
        "list" | "lista" => {
            let (positional, _flags) = split_args(rest);
            let path = path_or_dot(&positional, 0);
            match engine.load_package(&path) {
                Ok(pkg) => {
                    println!(
                        "pakiet {} {} ({} modułów, jeden program)",
                        pkg.name,
                        pkg.version,
                        pkg.modules.len()
                    );
                    for m in &pkg.modules {
                        let file = m
                            .file
                            .as_ref()
                            .map(|f| f.display().to_string())
                            .unwrap_or_else(|| "-".to_string());
                        println!("  {} [{}] {}", m.name, m.label, file);
                    }
                    if !pkg.capabilities.is_empty() {
                        println!("capabilities: {}", pkg.capabilities.join(", "));
                    }
                    println!(
                        "strażnik zlom-ai: {}",
                        match pkg.guard_ai {
                            cx80::GuardAi::Required => "required",
                            cx80::GuardAi::Optional => "optional",
                        }
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e),
            }
        }
        "index" | "indeks" => {
            match cx80::swapsrv_autostart::fetch_index() {
                Some(json) => {
                    if rest.iter().any(|a| a == "--json") {
                        println!("{json}");
                    } else {
                        let names =
                            cx80::swapsrv_autostart::parse_index_program_names(&json);
                        println!(
                            "index SWAPSRV: {} programów: {}",
                            names.len(),
                            names.join(", ")
                        );
                        println!("pełny index: cx80 index --json albo swapsrv index");
                    }
                    ExitCode::SUCCESS
                }
                None => fail(
                    "SWAPSRV niedostępny (autostart wyłączony albo brak binarki swapsrv); spróbuj: swapsrv ensure",
                ),
            }
        }
        "languages" | "jezyki" => {
            println!("CX80 miesza składnię 11 języków (jedna przestrzeń nazw):");
            for lang in CoreLanguage::all() {
                let aliases = match lang {
                    CoreLanguage::Node => "node, javascript, js",
                    CoreLanguage::Python => "python, py",
                    CoreLanguage::Rust => "rust, rs",
                    CoreLanguage::Kotlin => "kotlin, kt",
                    CoreLanguage::Ruby => "ruby, rb",
                    CoreLanguage::Cpp => "cpp, c++",
                    CoreLanguage::C => "c",
                    CoreLanguage::Mould => "mould",
                    CoreLanguage::Go => "go, golang",
                    CoreLanguage::Java => "java",
                    CoreLanguage::Php => "php",
                };
                println!(
                    "  {:8} .{:<6} ({})",
                    lang_label(lang),
                    lang.extension(),
                    aliases
                );
            }
            println!("Skrypty język2język Translations i translate zostają bez zmian.");
            ExitCode::SUCCESS
        }

        "cores" | "rdzenie" => {
            let (_positional, flags) = split_args(rest);
            if has_flag(&flags, "--json") {
                println!("{{");
                println!("  \"engine\": \"cx80\", \"version\": \"{VERSION}\",");
                println!("  \"cores\": [");
                for (i, core) in engine.cores().iter().enumerate() {
                    let r = core.rules();
                    println!(
                        "    {{\"core\": \"{}\", \"language\": \"{}\", \"extensions\": [{}], \"version\": \"{}\", \"parse\": true, \"emit\": true, \"check\": true}}{}",
                        r.label,
                        r.language.name(),
                        r.extensions
                            .iter()
                            .map(|e| format!("\"{e}\""))
                            .collect::<Vec<_>>()
                            .join(", "),
                        r.version,
                        if i + 1 < engine.cores().len() { "," } else { "" }
                    );
                }
                println!("  ]");
                println!("}}");
            } else {
                println!(
                    "CX80 silnik: {} rdzeni języków (parse/emit/check każdy)",
                    engine.cores().len()
                );
                for core in engine.cores() {
                    let r = core.rules();
                    println!(
                        "  {:8} .{:<6} rdzeń {} | parse emit check | print: {} | bloki: {}",
                        r.label, r.extensions[0], r.version, r.print_forms[0], r.block_style
                    );
                }
                println!("Szczegóły: cx80 core <jezyk> info; self-test: cx80 engine test");
            }
            ExitCode::SUCCESS
        }
        "core" | "rdzen" => {
            let (positional, _flags) = split_args(rest);
            let Some(lang_word) = positional.first() else {
                return usage_err(
                    "core wymaga języka: cx80 core <jezyk> info|check <plik>|emit <plik>",
                );
            };
            let Some(core) = engine.core_named(lang_word) else {
                return usage_err(&format!(
                    "nieznany rdzeń '{lang_word}' (rust, mould, python, kotlin, node, c, cpp, ruby, go, java, php)"
                ));
            };
            let action = positional.get(1).map(|s| s.as_str()).unwrap_or("info");
            match action {
                "info" => {
                    let r = core.rules();
                    println!(
                        "rdzeń {} silnika CX80 (wersja rdzenia {})",
                        r.label, r.version
                    );
                    println!(
                        "  język: {} (aliasy: {})",
                        r.language.name(),
                        if r.aliases.is_empty() {
                            "-".to_string()
                        } else {
                            r.aliases.join(", ")
                        }
                    );
                    println!(
                        "  rozszerzenia: {}",
                        r.extensions
                            .iter()
                            .map(|e| format!(".{e}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    println!("  możliwości: parse, emit, check, wykrywanie składni (score)");
                    println!("  print: {}", r.print_forms.join(" | "));
                    println!("  przypisania: {}", r.assign_forms.join(" | "));
                    println!("  funkcje: {}", r.function_forms.join(" | "));
                    println!("  komentarze: {}", r.comment_forms.join(" | "));
                    println!("  literały: {}", r.literals.join(" | "));
                    println!("  bloki: {}", r.block_style);
                    println!("  snippet dowodowy (wypisuje 42):");
                    for line in r.snippet.lines() {
                        println!("    {line}");
                    }
                    ExitCode::SUCCESS
                }
                "check" => {
                    let Some(file) = positional.get(2) else {
                        return usage_err(
                            "core check wymaga pliku: cx80 core <jezyk> check <plik>",
                        );
                    };
                    match std::fs::read_to_string(file) {
                        Ok(source) => {
                            let check = engine.check_as(core.language(), &source, file);
                            println!(
                                "rdzeń {} check {}: {} (score składni {})",
                                check.label,
                                file,
                                if check.ok { "OK" } else { "FAIL" },
                                check.score
                            );
                            if let Some(error) = &check.error {
                                eprintln!("cx80: {error}");
                            }
                            if check.ok {
                                ExitCode::SUCCESS
                            } else {
                                ExitCode::from(2)
                            }
                        }
                        Err(e) => fail(&format!("{file}: {e}")),
                    }
                }
                "emit" => {
                    let Some(file) = positional.get(2) else {
                        return usage_err("core emit wymaga pliku: cx80 core <jezyk> emit <plik>");
                    };
                    match std::fs::read_to_string(file)
                        .map_err(|e| format!("{file}: {e}"))
                        .and_then(|source| engine.parse_mixed(&source, file))
                        .and_then(|program| engine.emit(core.language(), &program))
                    {
                        Ok(text) => {
                            print!("{text}");
                            if !text.ends_with('\n') {
                                println!();
                            }
                            ExitCode::SUCCESS
                        }
                        Err(e) => fail(&e),
                    }
                }
                other => usage_err(&format!(
                    "nieznana akcja rdzenia '{other}' (info|check|emit)"
                )),
            }
        }
        "engine" | "silnik" => {
            let (positional, flags) = split_args(rest);
            match positional.first().map(|s| s.as_str()) {
                None | Some("info") => {
                    println!("CX80 silnik {VERSION} — {TAGLINE}");
                    println!("Architektura: 11 rdzeni języków -> wspólne AST/IR CX80 -> emit/build");
                    for core in engine.cores() {
                        let r = core.rules();
                        println!(
                            "  rdzeń {:8} .{:<6} parse/emit/check, snippet dowodowy 42",
                            r.label, r.extensions[0]
                        );
                    }
                    println!("Pipeline: parse (pomieszany albo rdzeń) -> check (strażnik zlom-ai) -> emit/build (Rust + rustc)");
                    println!("Osadzanie: biblioteka cx80, Engine::new() (examples/engine.rs, docs/cx80-silnik.md)");
                    println!("Self-test: cx80 engine test");
                    println!("Skrypty język2język Translations i translate zostają bez zmian.");
                    ExitCode::SUCCESS
                }
                Some("test") => {
                    let report = engine.self_test();
                    if has_flag(&flags, "--json") {
                        print!("{}", report.to_json());
                    } else {
                        print!("{}", report.to_text());
                    }
                    if report.ok() {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(1)
                    }
                }
                Some(other) => usage_err(&format!("nieznana akcja silnika '{other}' (info|test)")),
            }
        }
        "mould" => match cx80::mould_core::mould_command(rest) {
            Ok(text) => {
                print!("{text}");
                if !text.ends_with('\n') {
                    println!();
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        other => usage_err(&format!("nieznana komenda '{other}'")),
    }
}
