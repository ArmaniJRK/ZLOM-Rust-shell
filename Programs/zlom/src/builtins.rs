//! Komendy wbudowane ZLOM-a.
//!
//! Każda zwraca status wyjścia i pisze do przekazanych strumieni,
//! dzięki czemu działa też w potoku i z przekierowaniem.

use crate::shell::Shell;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const BUILTINS: &[(&str, &str)] = &[
    (":", ": — nic nie rób, status 0"),
    ("android", "android tools|devices|install|shell|logcat|reboot|push|pull|usb|switch — adb/fastboot (android-tools), heimdall, usb_modeswitch; instalacja: rdza install android-tools"),
    ("flash", "flash devices|info|PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]|heimdall PARTYCJA OBRAZ|heimdall pit — flashowanie własnego urządzenia z potwierdzeniem, allowlista partycji, bez unlock/FRP"),
    ("serial", "serial list|open [PORT] [BAUD]|plink HOST|--serial PORT [BAUD] — terminal serial (picocom/minicom/screen) i PuTTY/plink"),
    ("alias", "alias [nazwa='wartość'] — pokaż lub ustaw aliasy"),
    ("backup", "backup create [nazwa] [--keep N]|list|show|verify|restore <nazwa> [--force]|delete <nazwa> — snapshoty sesji/configu/pluginów (~/.zlom/backups, SHA-256)"),
    ("bg", "bg [%id] — wznów zadanie w tle (SIGCONT)"),
    ("break", "break [n] — przerwij pętlę (n poziomów)"),
    ("builtin", "builtin komenda [argumenty] — wymuś builtin"),
    ("cd", "cd [katalog|-|~] — zmień katalog (domyślnie $HOME)"),
    ("rdza", "rdza [argumenty] — menedżer pakietów RDZA z PATH albo bundlowany Programs/rdza"),
    ("config", "config [init|edit|path] — konfiguracja ~/.zlom/config.rdza (format .rdza): pokaż / utwórz przykład / otwórz w $EDITOR"),
    ("command", "command [-v] komenda — pomiń funkcję/alias"),
    ("coproc", "coproc [NAZWA] komenda / coproc [NAZWA] { ...; } — proces współbieżny; ${NAZWA[0]} fd czytania, ${NAZWA[1]} fd pisania, $NAZWA_PID"),
    ("continue", "continue [n] — następna iteracja pętli (n poziomów)"),
    ("declare", "declare [-a|-A|-n|-i|-r|-x|-p|-f] [nazwa[=wartość]...] — deklaracje; -A tablica asocjacyjna, -n nameref"),
    ("dirs", "dirs — stos katalogów (pushd/popd)"),
    ("doctor", "doctor [--json] [--fix] — ZLOM Doctor: diagnostyka środowiska RDZA (programy, configi, platforma, tor, PATH, dysk)"),
    ("watch", "watch <ścieżka...> [--exec KOMENDA] [-r] [--debounce MS] [--notify-on-error] — ZLOM Watch: monitorowanie plików (inotify/polling)"),
    ("session", "session list|save|restore|show|delete|mux <nazwa> — ZLOM Session: sesje terminala (cwd/env/historia) + mux"),
    ("sysmon", "sysmon [--json] [--top] [--cpu-max PCT] — ZLOM Sysmon: monitoring CPU/RAM/dysk/sieć/procesy"),
    ("cron", "cron add --every CZAS|--schedule \"MIN GODZ DZIEN MIES DZIEN_TYG\" [--script PLIK] -- KOMENDA | list|show|run|enable|disable|remove <id|nazwa> | run-due [--dry-run] | daemon [--detach|--stop] | status — zadania cykliczne (~/.zlom/cron.rdza 0600)"),
    ("queue", "queue add [--priority N] [--retries N] [--script PLIK] -- KOMENDA | list|show|cancel|retry|remove <id|nazwa> | run [--once|--max N] | worker [--detach|--stop] | clear | status — kolejka zadań sekwencyjnych (~/.zlom/queue.rdza)"),
    ("notify", "notify on|off|status|send [--force] TREŚĆ|test|log [N] | notify run -- KOMENDA — powiadomienia o błędach (opt-in: dzwonek, notify-send/termux-notification, ~/.zlom/notifications.log)"),
    ("disown", "disown [%id...] — usuń zadanie z listy zadań"),
    ("echo", "echo [-n] [-e] [tekst...] — wypisz tekst"),
    ("env", "env [NAZWA=wartość...] [komenda] — środowisko / uruchom z środowiskiem"),
    ("eval", "eval tekst... — wykonaj tekst jako komendy"),
    ("exec", "exec [komenda] — zastąp powłokę komendą / trwałe przekierowania"),
    ("exit", "exit [kod] — zakończ powłokę"),
    ("export", "export [NAZWA[=wartość]...] — eksportuj zmienne do procesów potomnych"),
    ("false", "false — zwróć status 1"),
    ("fg", "fg [%id] — zadanie na pierwszy plan (SIGCONT + terminal)"),
    ("hash", "hash — brak tablicy haszującej, zawsze status 0"),
    ("help", "help [komenda] — pomoc"),
    ("history", "history [-c] — historia komend (~/.zlom_history, !! i !n rozwijają)"),
    ("jobs", "jobs [-l|-p] — zadania: Running/Stopped/Done"),
    ("kill", "kill [-s SYGNAŁ|-SYGNAŁ] pid|%id... — wyślij sygnał (wbudowany, kill(2)); kill -l lista"),
    ("let", "let wyrażenie... — arytmetyka, status 0 gdy wynik != 0"),
    ("local", "local [nazwa[=wartość]...] — zmienne lokalne funkcji"),
    ("mux", "mux new <nazwa> [katalog] [-d] | attach <nazwa> | list | windows <nazwa> | detach | kill <nazwa> — multiplekser: sesje, okna i panele, kolory SGR, scrollback (Ctrl-B %/\" podział, c/n/p okna, [ scroll, d detach)"),
    ("man", "man [program|--list] — strona man programu ZLOM (zlom, rdza, cola, swapsrv, translate, mouldc, język2język)"),
    ("mapfile", "mapfile [-t] [tablica] — wczytaj linie stdin do tablicy (też readarray)"),
    ("popd", "popd — wróć do katalogu ze stosu"),
    ("plugin", "plugin list|search [zapytanie]|info <nazwa>|install <katalog|nazwa[@wersja]> [--force]|publish|fetch|enable|disable <nazwa>|run <nazwa> [--trust-native] [args] — pluginy API 2.0 + rejestr SWAPSRV (manifest plugin.rdza, Python/Rust/native, uprawnienia, sandbox)"),
    ("printf", "printf [-v zmienna] format [argumenty] — formatowane wyjście %s %d %x %f %c %%; -v zapisuje do zmiennej"),
    ("pushd", "pushd [katalog] — odłóż katalog na stos i przejdź"),
    ("pwd", "pwd [-L|-P] — bieżący katalog"),
    ("read", "read [-r] [-s] [-t sekundy] [-p prompt] [-a tablica] [nazwa...] — wczytaj linię; -s bez echo, -t timeout (status 142)"),
    ("readonly", "readonly [nazwa[=wartość]...] — zmienne tylko do odczytu"),
    ("return", "return [kod] — wróć z funkcji/source"),
    ("set", "set [-- argumenty] / set -e -u -x -o pipefail — parametry i opcje powłoki"),
    ("shift", "shift [n] — przesuń parametry pozycyjne"),
    ("source", "source plik [argumenty] — wykonaj plik w bieżącej powłoce (też: .)"),
    ("test", "test wyrażenie / [ wyrażenie ] — -e -f -d -z -n = != -eq -lt ! -a -o"),
    ("time", "time komenda — zmierz czas wykonania (real)"),
    ("mould", "mould check|info|emit|run plik.mould — rdzeń MOULD obok rdzenia Rust (kształty, capability)"),
    ("translate", "translate [--from J] [--to J] [-o plik] [plik] / translate --run plik.py [args] — tłumacz kodu (translate --help)"),
    ("swapsrv", "swapsrv [argumenty] — serwer modułów SWAPSRV z PATH albo bundlowany Programs/swapsrv; SWAPSRV_URL/SWAPSRV_TOKEN"),
    ("tor", "tor on|off|status [host:port] — transport Tor dla komend potomnych (ALL_PROXY=socks5h://127.0.0.1:9050, RDZA_TOR=1)"),
    ("tui", "tui — pełnoekranowy przeglądacz: historia / pliki / zadania (Tab, /, Enter, q)"),
    ("trap", "trap ['komenda'|''|-] SYGNAŁ...|EXIT|ERR / trap [-p] — obsługa sygnałów i wyjścia"),
    ("true", "true — zwróć status 0"),
    ("type", "type nazwa... — czym jest nazwa (funkcja/builtin/alias/plik)"),
    ("typeset", "typeset — jak declare"),
    ("unalias", "unalias [-a] nazwa... — usuń aliasy"),
    ("umask", "umask [maska] — maska uprawnień plików"),
    ("unset", "unset [-f|-v|-n] NAZWA... — usuń zmienne/funkcje (też arr[i], map[klucz]); -n usuwa sam nameref"),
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
            let physical = args.iter().any(|a| a == "-P");
            let cwd = if physical {
                std::env::current_dir()
                    .and_then(std::fs::canonicalize)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default()
            } else {
                shell
                    .get_var("PWD")
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        std::env::current_dir()
                            .map(|p| p.to_string_lossy().to_string())
                            .unwrap_or_default()
                    })
            };
            let _ = writeln!(out, "{cwd}");
            0
        }
        "echo" => cmd_echo(args, out),
        "export" => cmd_export(shell, args, out, err),
        "unset" => cmd_unset(shell, args, err),
        "env" => cmd_env(shell, args, out, err),
        "set" => cmd_set(shell, args, out, err),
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
        "help" => cmd_help(shell, args, out, err),
        "man" => cmd_man(shell, args, out, err),
        "history" => {
            if args.first().map(|s| s.as_str()) == Some("-c") {
                shell.history.clear();
                0
            } else {
                for (idx, entry) in shell.history.iter().enumerate() {
                    let _ = writeln!(out, "{:5}  {}", idx + 1, entry);
                }
                0
            }
        }
        "alias" => cmd_alias(shell, args, out, err),
        "unalias" => {
            if args.first().map(|s| s.as_str()) == Some("-a") {
                shell.aliases.clear();
                0
            } else {
                let mut status = 0;
                for name in args {
                    if shell.aliases.remove(name).is_none() {
                        let _ = writeln!(err, "zlom: unalias: {name}: brak aliasu");
                        status = 1;
                    }
                }
                status
            }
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
        "jobs" => cmd_jobs(shell, args, out),
        "fg" => cmd_fg(shell, args, out, err),
        "wait" => cmd_wait(shell, args, err),
        "kill" => cmd_kill(shell, args, out, err),
        ":" => 0,
        "eval" => crate::exec::run_source(shell, &args.join(" ")),
        "shift" => cmd_shift(shell, args, err),
        "return" => cmd_return(shell, args, err),
        "break" => cmd_break_continue(shell, args, err, true),
        "continue" => cmd_break_continue(shell, args, err, false),
        "let" => cmd_let(shell, args, err),
        "read" => cmd_read(shell, args, err),
        "printf" => cmd_printf(shell, args, out, err),
        "mapfile" | "readarray" => cmd_mapfile(shell, args, err),
        "hash" => 0,
        "bg" => cmd_bg(shell, args, out, err),
        "disown" => cmd_disown(shell, args, err),
        "pushd" => cmd_pushd(shell, args, out, err),
        "popd" => cmd_popd(shell, args, out, err),
        "dirs" => {
            let cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut parts = vec![cwd];
            parts.extend(shell.dir_stack.iter().rev().cloned());
            let _ = writeln!(out, "{}", parts.join(" "));
            0
        }
        "umask" => cmd_umask(args, out, err),
        "config" => cmd_config(shell, args, out, err),
        "tui" => cmd_tui(shell, args, out, err),
        "mould" => match crate::mould_core::mould_command(args) {
            Ok(text) => {
                let _ = write!(out, "{text}");
                if !text.ends_with('\n') {
                    let _ = writeln!(out);
                }
                0
            }
            Err(e) => {
                let _ = writeln!(err, "mould: {e}");
                1
            }
        },
        "translate" => crate::translate_cmd::cmd_translate(shell, args, out, err),
        "rdza" => cmd_rdza(shell, args, err),
        "tor" => cmd_tor(shell, args, out, err),
        "mux" => crate::mux::run_cli(args),
        "swapsrv" => cmd_swapsrv(shell, args, err),
        "trap" => cmd_trap(shell, args, out, err),
        "plugin" => crate::plugin_api::cmd_plugin(shell, args, out, err),
        "doctor" => crate::tools::cmd_doctor(Some(shell), args, out, err),
        "watch" => crate::tools::cmd_watch(args, out, err),
        "session" => crate::tools::cmd_session(Some(shell), args, out, err),
        "backup" => crate::backup::cmd_backup(Some(shell), args, out, err),
        "cron" => crate::automation::cmd_cron(Some(shell), args, out, err),
        "queue" => crate::automation::cmd_queue(Some(shell), args, out, err),
        "notify" => crate::automation::cmd_notify(Some(shell), args, out, err),
        "sysmon" => crate::tools::cmd_sysmon(args, out, err),
        "android" => crate::android::cmd_android(shell, args, out, err),
        "flash" => crate::android::cmd_flash(shell, args, out, err),
        "serial" => crate::android::cmd_serial(shell, args, out, err),
        _ => {
            // Dynamiczne komendy pluginów API 2.0 (commands w
            // plugin.rdza): ładowane na żądanie, bez restartu.
            let home = shell.get_var("HOME")?.to_string();
            let manifest = crate::plugin_api::find_command(&home, name)?;
            crate::plugin_api::run_manifest(shell, &home, &manifest, args, false, false, out, err)
        }
    };
    Some(status)
}

/// `config` — konfiguracja ~/.zlom/config.rdza w formacie .rdza
/// (z RDZA): bez argumentów pokazuje skuteczną konfigurację,
/// `config init` zapisuje przykład (nie nadpisuje), `config edit`
/// otwiera w $EDITOR (domyślnie vi), `config path` wypisuje ścieżkę.
fn cmd_config(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let home = match shell.get_var("HOME") {
        Some(home) => home.to_string(),
        None => {
            let _ = writeln!(err, "zlom: config: HOME nieustawione");
            return 1;
        }
    };
    let path = crate::config::config_path(&home);
    match args.first().map(|s| s.as_str()) {
        None => {
            let cfg = crate::config::load(&home);
            let _ = write!(out, "{}", crate::config::describe(&cfg));
            0
        }
        Some("path") => {
            let _ = writeln!(out, "{}", path.display());
            0
        }
        Some("init") => {
            if let Some(parent) = path.parent() {
                // Katalog 0700 (config jest zaufany tylko przy
                // niezapisywalnym dla grupy/innych ~/.zlom).
                let mut builder = std::fs::DirBuilder::new();
                builder.recursive(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                if let Err(e) = builder.create(parent) {
                    if e.kind() != std::io::ErrorKind::AlreadyExists {
                        let _ = writeln!(err, "zlom: config: {e}");
                        return 1;
                    }
                }
            }
            // create_new: istniejący plik/symlink = błąd, bez
            // nadpisywania celu symlinka (race exists->write).
            let created = {
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                options
                    .open(&path)
                    .and_then(|mut file| file.write_all(crate::config::example().as_bytes()))
            };
            match created {
                Ok(()) => {
                    let lang = crate::i18n::language_from(
                        shell.get_var("ZLOM_LANG"),
                        shell.get_var("LANG"),
                    );
                    let _ = writeln!(
                        out,
                        "{}",
                        crate::i18n::trf_lang(
                            lang,
                            "config_written",
                            &[&path.display().to_string()]
                        )
                    );
                    0
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = writeln!(
                        err,
                        "zlom: config: {} już istnieje, nie nadpisuję",
                        path.display()
                    );
                    1
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: config: {e}");
                    1
                }
            }
        }
        Some("edit") => {
            if !path.exists() {
                let _ = writeln!(
                    err,
                    "zlom: config: brak {}, najpierw: config init",
                    path.display()
                );
                return 1;
            }
            let editor = shell.get_var("EDITOR").unwrap_or("vi").to_string();
            let mut parts = editor.split_whitespace();
            let program = parts.next().unwrap_or("vi");
            let resolved = if program.contains('/') {
                Some(PathBuf::from(program))
            } else {
                find_in_path(shell, program)
            };
            let Some(resolved) = resolved else {
                let _ = writeln!(err, "zlom: config edit: {program}: nie znaleziono w PATH");
                return 127;
            };
            let mut command = std::process::Command::new(&resolved);
            command.args(parts).arg(&path);
            command.env_clear();
            for (key, value) in shell.child_env() {
                command.env(key, value);
            }
            match command.status() {
                Ok(status) => crate::exec::exit_status_code(&status),
                Err(e) => {
                    let _ = writeln!(err, "zlom: config edit: {program}: {e}");
                    126
                }
            }
        }
        Some(other) => {
            let _ = writeln!(
                err,
                "zlom: config: nieznana opcja: {other} (init|edit|path)"
            );
            2
        }
    }
}

/// `tui` — pełnoekranowy przeglądacz historii/plików/zadań
/// (adaptacja TUI z RDZA, bez crossterma). Enter w Historii
/// wykonuje komendę, Enter na katalogu w Plikach robi cd.
fn cmd_tui(shell: &mut Shell, _args: &[String], _out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match crate::tui::run(shell) {
        Ok(crate::tui::TuiAction::None) => 0,
        Ok(crate::tui::TuiAction::Execute(command)) => {
            crate::exec::run_line_expanded(shell, &command);
            shell.last_status
        }
        Ok(crate::tui::TuiAction::Cd(path)) => {
            if change_dir(shell, &path, err) {
                0
            } else {
                1
            }
        }
        Err(e) => {
            let _ = writeln!(err, "zlom: {e}");
            1
        }
    }
}

/// `rdza ...`: passthrough do binarki `rdza` z PATH (menedżer
/// pakietów RDZA). Gdy jej nie ma, jasna polska podpowiedź,
/// jak ją zbudować/zainstalować, i status 127.
/// Bundlowana RDZA: Programs/rdza/target/release/rdza względem
/// binarki zlom (Programs/zlom/target/release/zlom) albo repo.
/// Bundlowany program z drzewa repo: tylko gdy właściciel to my
/// albo root i brak zapisu dla grupy/innych — podstawiona binarka
/// w niezaufanym drzewie nie wykona się po wpisaniu `rdza`.
fn trusted_bundled(path: &Path) -> bool {
    if !is_executable(path) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match std::fs::metadata(path) {
            Ok(meta) => {
                (meta.uid() == crate::sys::getuid() || meta.uid() == 0) && meta.mode() & 0o022 == 0
            }
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn bundled_rdza() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    for _ in 0..6 {
        for candidate in [
            dir.join("Programs/rdza/target/release/rdza"),
            dir.join("rdza/target/release/rdza"),
            dir.join("../rdza/target/release/rdza"),
        ] {
            if trusted_bundled(&candidate) {
                return Some(candidate);
            }
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn bundled_swapsrv() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    for _ in 0..6 {
        for candidate in [
            dir.join("Programs/swapsrv/target/release/swapsrv"),
            dir.join("swapsrv/target/release/swapsrv"),
            dir.join("../swapsrv/target/release/swapsrv"),
        ] {
            if trusted_bundled(&candidate) {
                return Some(candidate);
            }
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

/// `swapsrv ...`: passthrough do binarki swapsrv (PATH albo bundlowana
/// Programs/swapsrv). SWAPSRV_URL/SWAPSRV_TOKEN idą w środowisku dziecka;
/// `tor on` ustawia proxy dla połączeń przez Tora.
fn cmd_swapsrv(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    match find_in_path(shell, "swapsrv").or_else(bundled_swapsrv) {
        Some(path) => {
            let mut command = std::process::Command::new(&path);
            command.args(args);
            command.env_clear();
            for (key, value) in shell.child_env() {
                command.env(key, value);
            }
            if std::env::var_os("SWAPSRV_URL").is_none() {
                command.env("SWAPSRV_URL", "http://127.0.0.1:7421");
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                unsafe {
                    command.pre_exec(|| {
                        crate::sys::reset_child_signals();
                        Ok(())
                    });
                }
            }
            match command.status() {
                Ok(status) => crate::exec::exit_status_code(&status),
                Err(e) => {
                    let _ = writeln!(err, "zlom: swapsrv: {}: {e}", path.display());
                    126
                }
            }
        }
        None => {
            let _ = writeln!(err, "zlom: swapsrv: nie znaleziono `swapsrv` w PATH ani bundlowanej Programs/swapsrv/target/release/swapsrv");
            let _ = writeln!(
                err,
                "  zbuduj: cd Programs/swapsrv && cargo build --release"
            );
            127
        }
    }
}

fn cmd_rdza(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    match find_in_path(shell, "rdza").or_else(bundled_rdza) {
        Some(path) => {
            let mut command = std::process::Command::new(&path);
            command.args(args);
            command.env_clear();
            for (key, value) in shell.child_env() {
                command.env(key, value);
            }
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                unsafe {
                    command.pre_exec(|| {
                        crate::sys::reset_child_signals();
                        Ok(())
                    });
                }
            }
            match command.status() {
                Ok(status) => crate::exec::exit_status_code(&status),
                Err(e) => {
                    let _ = writeln!(err, "zlom: rdza: {}: {e}", path.display());
                    126
                }
            }
        }
        None => {
            let _ = writeln!(err, "zlom: rdza: nie znaleziono `rdza` w PATH ani bundlowanej Programs/rdza/target/release/rdza");
            let _ = writeln!(err, "RDZA to menedżer pakietów w Rust. Żeby go używać:");
            let _ = writeln!(err, "  1. RDZA jest w tym repo: Programs/rdza");
            let _ = writeln!(
                err,
                "  2. zbuduj: cd Programs/rdza && cargo build --release"
            );
            let _ = writeln!(
                err,
                "  3. potem `rdza` w zlom znajdzie ją sam, albo dodaj target/release do PATH"
            );
            let _ = writeln!(err, "  4. potem: rdza --help");
            127
        }
    }
}

/// `tor on|off|status [host:port]` — transport Tor/HTTPS powłoki.
/// `on` eksportuje do komend potomnych ALL_PROXY/all_proxy
/// (socks5h, DNS przez Tora; curl/wget/rdza to honorują) oraz
/// RDZA_TOR=1 i RDZA_TOR_PROXY, NO_PROXY dla localhost.
/// Sprawdza osiągalność SOCKS (domyślnie 127.0.0.1:9050, albo
/// $ZLOM_TOR_SOCKS / argument, np. Orbot 127.0.0.1:9150):
/// gdy Tor nie działa, zmienne i tak są ustawione, ale status
/// to 1 i leci podpowiedź, jak go uruchomić. `off` zdejmuje
/// zmienne. HTTPS bez Tora działa jak dotąd (curl/wget wprost).
fn tor_socks_addr(shell: &Shell, arg: Option<&str>) -> String {
    // Zdejmij schemat i ewentualne user:haslo@ — adres SOCKS to
    // samo host:port, a dane logowania nie mogą trafiać do wyjścia.
    let strip = |addr: &str| -> String {
        let addr = addr
            .trim()
            .trim_start_matches("socks5h://")
            .trim_start_matches("socks5://")
            .trim_end_matches('/');
        match addr.rfind('@') {
            Some(at) => addr[at + 1..].to_string(),
            None => addr.to_string(),
        }
    };
    if let Some(addr) = arg {
        return strip(addr);
    }
    if let Some(addr) = shell.get_var("ZLOM_TOR_SOCKS") {
        return strip(addr);
    }
    if let Some(proxy) = shell.get_var("ALL_PROXY") {
        if proxy.starts_with("socks5h://") || proxy.starts_with("socks5://") {
            return strip(proxy);
        }
    }
    "127.0.0.1:9050".to_string()
}

fn tor_reachable(addr: &str) -> bool {
    use std::net::ToSocketAddrs;
    let Ok(mut addrs) = addr.to_socket_addrs() else {
        return false;
    };
    addrs.any(|a| {
        std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_millis(1500)).is_ok()
    })
}

fn cmd_tor(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match args.first().map(|s| s.as_str()).unwrap_or("status") {
        "on" | "enable" => {
            let addr = tor_socks_addr(shell, args.get(1).map(|s| s.as_str()));
            if !addr.contains(':') {
                let _ = writeln!(
                    err,
                    "zlom: tor: adres SOCKS musi być host:port, np. 127.0.0.1:9050"
                );
                return 2;
            }
            let proxy = format!("socks5h://{addr}");
            shell.set_var("ALL_PROXY", &proxy, true);
            shell.set_var("all_proxy", &proxy, true);
            shell.set_var("RDZA_TOR", "1", true);
            shell.set_var("RDZA_TOR_PROXY", &proxy, true);
            shell.set_var("NO_PROXY", "localhost,127.0.0.1", true);
            shell.set_var("no_proxy", "localhost,127.0.0.1", true);
            if tor_reachable(&addr) {
                let _ = writeln!(
                    out,
                    "tor: włączony, SOCKS {proxy} odpowiada; komendy potomne idą przez Tora"
                );
                0
            } else {
                let _ = writeln!(err, "zlom: tor: zmienne ustawione ({proxy}), ale SOCKS {addr} nie odpowiada — Tor nie działa");
                let _ = writeln!(err, "  uruchom Tora: Termux: pkg install tor, potem: tor &  (albo Orbot; jego SOCKS to zwykle 127.0.0.1:9150: tor on 127.0.0.1:9150)");
                1
            }
        }
        "off" | "disable" => {
            for name in [
                "ALL_PROXY",
                "all_proxy",
                "RDZA_TOR",
                "RDZA_TOR_PROXY",
                "NO_PROXY",
                "no_proxy",
            ] {
                shell.unset_var(name);
            }
            let _ = writeln!(
                out,
                "tor: wyłączony, komendy potomne łączą się wprost (HTTPS)"
            );
            0
        }
        "status" => {
            let addr = tor_socks_addr(shell, args.get(1).map(|s| s.as_str()));
            let proxy =
                crate::tools::redact_proxy_url(shell.get_var("ALL_PROXY").unwrap_or("(brak)"));
            let _ = writeln!(
                out,
                "tor: ALL_PROXY={proxy} RDZA_TOR={}",
                shell.get_var("RDZA_TOR").unwrap_or("(brak)")
            );
            let _ = writeln!(
                out,
                "tor: SOCKS {addr} osiągalny: {}",
                if tor_reachable(&addr) { "tak" } else { "nie" }
            );
            0
        }
        other => {
            let _ = writeln!(
                err,
                "zlom: tor: nieznana opcja: {other} (on|off|status [host:port])"
            );
            2
        }
    }
}

fn change_dir(shell: &mut Shell, target: &str, err: &mut dyn Write) -> bool {
    let old = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    match std::env::set_current_dir(target) {
        Ok(()) => {
            let new = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| target.to_string());
            shell.set_var("OLDPWD", &old, true);
            shell.set_var("PWD", &new, true);
            true
        }
        Err(e) => {
            let _ = writeln!(err, "zlom: cd: {target}: {e}");
            false
        }
    }
}

fn cmd_cd(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    if args.len() > 1 {
        let _ = writeln!(err, "zlom: cd: za dużo argumentów");
        return 1;
    }
    let print_target = args.first().map(|s| s.as_str()) == Some("-");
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
    if change_dir(shell, &target, err) {
        if print_target {
            // bash wypisuje nowy katalog po `cd -`.
            println!("{}", shell.get_var("PWD").unwrap_or(&target));
        }
        0
    } else {
        1
    }
}

fn cmd_pushd(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    match args.first() {
        None => {
            // Zamień bieżący z wierzchem stosu.
            match shell.dir_stack.pop() {
                Some(top) => {
                    shell.dir_stack.push(cwd);
                    if change_dir(shell, &top, err) {
                        let _ = writeln!(out, "{} {}", top, shell.dir_stack.join(" "));
                        0
                    } else {
                        1
                    }
                }
                None => {
                    let _ = writeln!(err, "zlom: pushd: pusty stos katalogów");
                    1
                }
            }
        }
        Some(dir) => {
            if change_dir(shell, dir, err) {
                shell.dir_stack.push(cwd);
                let new_cwd = shell.get_var("PWD").unwrap_or(dir).to_string();
                let mut parts = vec![new_cwd];
                parts.extend(shell.dir_stack.iter().rev().cloned());
                let _ = writeln!(out, "{}", parts.join(" "));
                0
            } else {
                1
            }
        }
    }
}

fn cmd_popd(shell: &mut Shell, _args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match shell.dir_stack.pop() {
        Some(dir) => {
            if change_dir(shell, &dir, err) {
                let cwd = shell.get_var("PWD").unwrap_or(&dir).to_string();
                let mut parts = vec![cwd];
                parts.extend(shell.dir_stack.iter().rev().cloned());
                let _ = writeln!(out, "{}", parts.join(" "));
                0
            } else {
                1
            }
        }
        None => {
            let _ = writeln!(err, "zlom: popd: pusty stos katalogów");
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
            "-E" => escapes = false,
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
    // Zamknięty stdout (>&-) to kod 1, jak w bashu. Rust std połyka
    // EBADF na stdout, więc sprawdzamy fd wprost.
    #[cfg(unix)]
    if !crate::sys::fd_is_open(1) {
        return 1;
    }
    let result = (if newline {
        writeln!(out, "{text}")
    } else {
        write!(out, "{text}")
    })
    .and_then(|_| out.flush());
    if result.is_err() {
        1
    } else {
        0
    }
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

/// Wbudowane opisy programów repo ZLOM dla `man <program>`.
/// Pełne strony roff są w man/*.1 (scripts/install-man.sh instaluje
/// je do ~/.local/share/man/man1 albo $PREFIX/share/man/man1).
const MAN_PAGES: &[(&str, &str, &str)] = &[
    ("zlom", "zlom [-c komenda] [skrypt] [argumenty]", "Powłoka w stylu bash/sh w Rust: podpowiedzi, mux, Plugin API 2.0, sandbox full|limits|off, doctor/watch/session/sysmon/backup, automatyzacja cron/queue/notify, auto-tłumaczenie skryptów. Opcje: -h/--help, -V/--version, --platform, --unsafe."),
    ("rdza", "rdza install|remove|update|repo|module|autopsy|meth|ffi ...", "Menedżer pakietów RDZA: repozytoria main/testing/swapsrv/mirror, transport Tor/HTTPS, podpisy, archiwa, Module Registry, Universal FFI. Opcje: -h/--help, -V/--version, --tor/--no-tor."),
    ("cola", "cola build|check|test|run|clean|apk|chimera|doctor|doc", "Natywny builder w miejscu cargo i make: manifest Cola.rdza/Cargo.rdza, rustc bez cargo i TOML, zależności path:/swapsrv: semver, workspace'y. Opcje: -h/--help, -V/--version, --release, --target."),
    ("swapsrv", "swapsrv serve|list|info|get|put|nikto|burp|replicate", "Dwukierunkowy serwer modułów i artefaktów Rust (.rlib/.so/.a/.o/binarki/.rdza), SHA-256 i podpis HMAC, publikacja za tokenem. Opcje: -h/--help, -V/--version, --kind, --platform."),
    ("translate", "translate --from J --to J [plik] [-o wyjście] [--run]", "Tłumacz kodu przez wspólny IR: Rust, Python, Kotlin, Node, C, C++, Ruby, MOULD. Podzbiór, nie pełna kompatybilność. Opcje: -h/--help, --version, --run."),
    ("mouldc", "mouldc build|run|check|emit|fmt|suggest plik.mould", "Kompilator języka MOULD do Rusta: kształty mould, capability w kodzie, manifest .rdza w źródle, nawiasy kwadratowe. Opcje: -h/--help, --version, --release."),
];

fn cmd_man(shell: &Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let langs = ["rust", "py", "kotlin", "node", "c", "cpp", "ruby", "mould"];
    let pair = |name: &str| -> Option<(String, String)> {
        let (a, b) = name.split_once('2')?;
        if langs.contains(&a) && langs.contains(&b) && a != b {
            Some((a.to_string(), b.to_string()))
        } else {
            None
        }
    };
    match args.first().map(|s| s.as_str()) {
        None | Some("-h" | "--help") => {
            let _ = writeln!(out, "man [program|--list] — strona man programu ZLOM");
            let _ = writeln!(out, "Programy: zlom, rdza, cola, swapsrv, translate, mouldc oraz 56 programów język2język (np. py2rust, mould2py).");
            let _ = writeln!(
                out,
                "Pełne strony: man/*.1 w repo, instalacja scripts/install-man.sh."
            );
            0
        }
        Some("--list") => {
            for (name, _, _) in MAN_PAGES {
                let _ = writeln!(out, "{name}");
            }
            for a in langs {
                for b in langs {
                    if a != b {
                        let _ = writeln!(out, "{a}2{b}");
                    }
                }
            }
            0
        }
        Some(name) => {
            if !crate::secure_io::valid_component_name(name) {
                let _ = writeln!(err, "zlom: man: nieprawidłowa nazwa strony");
                return 2;
            }
            // Strona z dysku ma pierwszeństwo; katalogi wspólne
            // z dopełnianiem ze stron man (suggest::man_dirs):
            // $ZLOM_MAN_DIR, ./man, względem binarki,
            // ~/.local/share/man/man1, $PREFIX/share/man/man1.
            let exe = std::env::current_exe().ok();
            let dirs = crate::suggest::man_dirs(
                shell.get_var("ZLOM_MAN_DIR"),
                shell.get_var("HOME"),
                shell.get_var("PREFIX"),
                exe.as_deref(),
            );
            for dir in &dirs {
                let file = dir.join(format!("{name}.1"));
                if let Ok(text) = crate::secure_io::read_capped_string(&file, 1024 * 1024) {
                    let _ = writeln!(
                        out,
                        "{}",
                        crate::secure_io::sanitize_display(&render_roff(&text))
                    );
                    return 0;
                }
            }
            if let Some((_, syn, desc)) = MAN_PAGES.iter().find(|(n, _, _)| *n == name) {
                let _ = writeln!(out, "{name} — {syn}\n\n{desc}\n\nPełna strona: man/{name}.1 (scripts/install-man.sh).");
                0
            } else if let Some((a, b)) = pair(name) {
                let _ = writeln!(out, "{name} [plik] [-o wyjście] [--run] — tłumacz kodu {a} -> {b} przez wspólny IR Translations. Opcje: -h/--help, --version, --run, -o. Pełna strona: man/{name}.1.");
                0
            } else {
                let _ = writeln!(
                    err,
                    "zlom: man: {name}: brak strony man (man --list pokazuje programy)"
                );
                1
            }
        }
    }
}

/// Minimalny renderer roff man do tekstu: nagłówki .SH, pogrubienia
/// .B, akapity .TP/.br; sekwencje \fB/\fI/\fR i \- zdejmowane.
fn render_roff(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if let Some(h) = line.strip_prefix(".SH ") {
            out.push_str(&format!("\n{h}\n"));
        } else if line.starts_with(".TH ") || line == ".br" {
            continue;
        } else if line == ".TP" {
            out.push('\n');
        } else {
            let clean = line
                .trim_start_matches(".B ")
                .replace("\\fB", "")
                .replace("\\fI", "")
                .replace("\\fR", "")
                .replace("\\-", "-")
                .replace("\\e", "\\");
            out.push_str(&clean);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

fn cmd_help(shell: &Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match args.first() {
        None => {
            let lang =
                crate::i18n::language_from(shell.get_var("ZLOM_LANG"), shell.get_var("LANG"));
            let _ = writeln!(
                out,
                "ZLOM {} — {}",
                env!("CARGO_PKG_VERSION"),
                crate::i18n::tr_lang(lang, "help_heading")
            );
            for (_, desc) in BUILTINS {
                let _ = writeln!(out, "  {desc}");
            }
            let _ = writeln!(out, "Składnia: | potok, > >> < 2> 2>&1 <<< <<EOF przekierowania, ; && || & !, $VAR ${{VAR}} $@ $# $? $$, $(...) $((...)), ~, glob * ? [...] **, {{a,b}}");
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
        Some(p) => p.clone(),
        None => {
            let _ = writeln!(err, "zlom: source: brak pliku");
            return 2;
        }
    };
    if shell.source_depth >= 64 {
        let _ = writeln!(
            err,
            "zlom: source: za głębokie zagnieżdżenie (limit 64, cykl?)"
        );
        return 1;
    }
    // Bez / szukamy najpierw w PATH, potem w bieżącym katalogu (jak
    // bash): plik w niezaufanym cwd nie przesłania PATH.
    let resolved = if path.contains('/') {
        path.clone()
    } else {
        find_in_path(shell, &path)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone())
    };
    // source pliku obcego języka: nie da się go wczytać do powłoki,
    // więc uruchamiamy go w podprocesie przez auto-tłumaczenie
    // X2rust --run (zmienne powłoki się nie zmienią).
    if crate::translate_cmd::foreign_language(&resolved).is_some()
        || crate::translate_cmd::foreign_shebang_file(&resolved)
    {
        let _ = writeln!(
            err,
            "zlom: source: {path}: plik obcego języka — uruchamiam w podprocesie przez auto-tłumaczenie, zmienne powłoki bez zmian"
        );
        if let Some(status) = crate::translate_cmd::try_auto_run(shell, &resolved, &args[1..], err)
        {
            return status;
        }
    }
    let capped = crate::secure_io::read_capped_string(
        Path::new(&resolved),
        crate::secure_io::MAX_SCRIPT_BYTES,
    );
    let content = match capped {
        Ok(content) => content,
        Err(e) => {
            let _ = writeln!(err, "zlom: source: {path}: {e}");
            return 1;
        }
    };
    let extra_args = &args[1..];
    shell.source_depth += 1;
    let result = if extra_args.is_empty() {
        let status = crate::exec::run_script(shell, &content);
        consume_return(shell, status)
    } else {
        shell.frames.push(crate::shell::Frame {
            positional: extra_args.to_vec(),
            locals: Default::default(),
            is_function: false,
            name: path.clone(),
        });
        let status = crate::exec::run_script(shell, &content);
        shell.frames.pop();
        consume_return(shell, status)
    };
    shell.source_depth -= 1;
    result
}

/// `return` w source kończy source, nie powłokę.
fn consume_return(shell: &mut Shell, status: i32) -> i32 {
    if let crate::shell::Flow::Return(code) = shell.flow {
        shell.flow = crate::shell::Flow::None;
        shell.last_status = code;
        code
    } else {
        status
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

/// Ocena wyrażenia `test`/`[ ]` (też używana przez `[[ ]]`).
/// Obsługuje !, -a, -o, nawiasy, operatory plikowe/tekstowe/liczbowe.
pub fn eval_test(args: &[String]) -> Result<bool, String> {
    let mut pos = 0usize;
    let value = eval_test_or(args, &mut pos)?;
    if pos != args.len() {
        return Err("za dużo argumentów".to_string());
    }
    Ok(value)
}

fn eval_test_or(args: &[String], pos: &mut usize) -> Result<bool, String> {
    let mut value = eval_test_and(args, pos)?;
    while args.get(*pos).map(|s| s.as_str()) == Some("-o") {
        *pos += 1;
        let rhs = eval_test_and(args, pos)?;
        value = value || rhs;
    }
    Ok(value)
}

fn eval_test_and(args: &[String], pos: &mut usize) -> Result<bool, String> {
    let mut value = eval_test_unary(args, pos)?;
    while args.get(*pos).map(|s| s.as_str()) == Some("-a") {
        // -a jako operator AND tylko gdy po nim stoi wyrażenie;
        // na początku primary -a znaczy "plik istnieje".
        *pos += 1;
        let rhs = eval_test_unary(args, pos)?;
        value = value && rhs;
    }
    Ok(value)
}

fn eval_test_unary(args: &[String], pos: &mut usize) -> Result<bool, String> {
    match args.get(*pos).map(|s| s.as_str()) {
        Some("!") => {
            *pos += 1;
            Ok(!eval_test_unary(args, pos)?)
        }
        Some("(") => {
            *pos += 1;
            let value = eval_test_or(args, pos)?;
            if args.get(*pos).map(|s| s.as_str()) == Some(")") {
                *pos += 1;
                Ok(value)
            } else {
                Err("brak )".to_string())
            }
        }
        _ => eval_test_primary(args, pos),
    }
}

fn eval_test_primary(args: &[String], pos: &mut usize) -> Result<bool, String> {
    let first = match args.get(*pos) {
        Some(arg) => arg.clone(),
        None => return Ok(false),
    };
    // Operator jednoargumentowy.
    if is_unary_file_op(&first) {
        if let Some(operand) = args.get(*pos + 1) {
            *pos += 2;
            return Ok(eval_unary_test(&first, operand));
        }
    }
    // Operator dwuargumentowy.
    if let (Some(op), Some(right)) = (args.get(*pos + 1), args.get(*pos + 2)) {
        if is_binary_test_op_str(op) {
            let (left, op, right) = (first, op.clone(), right.clone());
            *pos += 3;
            return eval_binary_test(&left, &op, &right);
        }
    }
    // Sam tekst: niepusty = prawda.
    *pos += 1;
    Ok(!first.is_empty())
}

fn is_unary_file_op(op: &str) -> bool {
    matches!(
        op,
        "-e" | "-f"
            | "-d"
            | "-z"
            | "-n"
            | "-r"
            | "-w"
            | "-x"
            | "-s"
            | "-L"
            | "-h"
            | "-b"
            | "-c"
            | "-p"
            | "-S"
            | "-g"
            | "-u"
            | "-k"
            | "-O"
            | "-G"
            | "-N"
            | "-a"
            | "-t"
    )
}

fn is_binary_test_op_str(op: &str) -> bool {
    matches!(
        op,
        "=" | "=="
            | "!="
            | "<"
            | ">"
            | "-eq"
            | "-ne"
            | "-lt"
            | "-le"
            | "-gt"
            | "-ge"
            | "-nt"
            | "-ot"
            | "-ef"
    )
}

fn eval_unary_test(op: &str, arg: &str) -> bool {
    let path = Path::new(arg);
    match op {
        "-z" => arg.is_empty(),
        "-n" => !arg.is_empty(),
        "-e" | "-a" => path.exists(),
        "-f" => path.is_file(),
        "-d" => path.is_dir(),
        "-s" => std::fs::metadata(path)
            .map(|m| m.len() > 0)
            .unwrap_or(false),
        "-L" | "-h" => std::fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false),
        "-r" | "-w" | "-x" => access_ok(path, op),
        "-t" => {
            let fd: i32 = arg.parse().unwrap_or(-1);
            is_terminal_fd(fd)
        }
        #[cfg(unix)]
        "-b" | "-c" | "-p" | "-S" | "-g" | "-u" | "-k" | "-O" | "-G" | "-N" => {
            unix_file_test(op, path)
        }
        #[cfg(not(unix))]
        "-b" | "-c" | "-p" | "-S" | "-g" | "-u" | "-k" | "-O" | "-G" | "-N" => false,
        _ => false,
    }
}

#[cfg(unix)]
fn access_ok(path: &Path, op: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    // Uproszczenie: bity uprawnień właściciela/grupy/innych bez ACL.
    // Dla roota wszystko jest czytelne/zapisywalne.
    let metadata = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return false,
    };
    if unsafe { libc_geteuid() } == 0 {
        return op != "-x" || metadata.permissions().mode() & 0o111 != 0;
    }
    let mode = metadata.permissions().mode();
    match op {
        "-r" => mode & 0o444 != 0,
        "-w" => mode & 0o222 != 0,
        "-x" => mode & 0o111 != 0,
        _ => false,
    }
}
#[cfg(not(unix))]
fn access_ok(path: &Path, _op: &str) -> bool {
    path.exists()
}

#[cfg(unix)]
extern "C" {
    #[link_name = "geteuid"]
    fn libc_geteuid() -> u32;
    #[link_name = "getegid"]
    fn libc_getegid() -> u32;
    #[link_name = "isatty"]
    fn libc_isatty(fd: i32) -> i32;
}

#[cfg(unix)]
fn is_terminal_fd(fd: i32) -> bool {
    unsafe { libc_isatty(fd) == 1 }
}
#[cfg(not(unix))]
fn is_terminal_fd(_fd: i32) -> bool {
    false
}

#[cfg(unix)]
fn unix_file_test(op: &str, path: &Path) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    let metadata = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => return false,
    };
    let file_type = metadata.file_type();
    match op {
        "-b" => file_type.is_block_device(),
        "-c" => file_type.is_char_device(),
        "-p" => file_type.is_fifo(),
        "-S" => file_type.is_socket(),
        "-g" => metadata.permissions().mode() & 0o2000 != 0,
        "-u" => metadata.permissions().mode() & 0o4000 != 0,
        "-k" => metadata.permissions().mode() & 0o1000 != 0,
        "-O" => metadata.uid() == unsafe { libc_geteuid() },
        "-G" => metadata.gid() == unsafe { libc_getegid() },
        "-N" => metadata.mtime() > metadata.atime(),
        _ => false,
    }
}

fn eval_binary_test(a: &str, op: &str, b: &str) -> Result<bool, String> {
    Ok(match op {
        "=" | "==" => a == b,
        "!=" => a != b,
        "<" => a < b,
        ">" => a > b,
        "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
            let x: i64 = a.parse().map_err(|_| format!("nie liczba: {a}"))?;
            let y: i64 = b.parse().map_err(|_| format!("nie liczba: {b}"))?;
            match op {
                "-eq" => x == y,
                "-ne" => x != y,
                "-lt" => x < y,
                "-le" => x <= y,
                "-gt" => x > y,
                _ => x >= y,
            }
        }
        "-nt" | "-ot" => {
            let time_a = std::fs::metadata(a).and_then(|m| m.modified()).ok();
            let time_b = std::fs::metadata(b).and_then(|m| m.modified()).ok();
            match (time_a, time_b) {
                (Some(ta), Some(tb)) => {
                    if op == "-nt" {
                        ta > tb
                    } else {
                        ta < tb
                    }
                }
                (Some(_), None) => op == "-nt",
                _ => false,
            }
        }
        "-ef" => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                match (std::fs::metadata(a), std::fs::metadata(b)) {
                    (Ok(ma), Ok(mb)) => ma.dev() == mb.dev() && ma.ino() == mb.ino(),
                    _ => false,
                }
            }
            #[cfg(not(unix))]
            {
                a == b
            }
        }
        _ => return Err(format!("nieznany operator: {op}")),
    })
}

/// Szuka wykonywalnego pliku w PATH powłoki.
pub fn find_in_path(shell: &Shell, name: &str) -> Option<PathBuf> {
    crate::secure_io::resolve_program(name, shell.get_var("PATH").unwrap_or(""))
}

#[cfg(unix)]
pub(crate) fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
pub(crate) fn is_executable(path: &Path) -> bool {
    // Windows: brak bitu x — decyduje rozszerzenie z PATHEXT.
    path.is_file()
        && path
            .file_name()
            .map(|name| {
                crate::os::has_executable_extension(
                    &name.to_string_lossy(),
                    std::env::var("PATHEXT").ok().as_deref(),
                )
            })
            .unwrap_or(false)
}

fn cmd_which(
    shell: &Shell,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
    type_mode: bool,
) -> i32 {
    let mut status = 0;
    let mut names: Vec<&String> = Vec::new();
    let mut terse = false;
    let mut all = false;
    let mut path_only = false;
    if type_mode {
        for arg in args {
            match arg.as_str() {
                "-t" => terse = true,
                "-a" => all = true,
                "-p" | "-P" => path_only = true,
                _ => names.push(arg),
            }
        }
    } else {
        names = args.iter().collect();
    }
    for name in names {
        if type_mode && (terse || all || path_only) {
            let mut found = false;
            if shell.aliases.contains_key(name) && !path_only {
                let _ = writeln!(out, "alias");
                found = true;
                if !all {
                    continue;
                }
            }
            if shell.functions.contains_key(name) && !path_only {
                let _ = writeln!(out, "function");
                found = true;
                if !all {
                    continue;
                }
            }
            if is_builtin(name) && !path_only {
                let _ = writeln!(out, "builtin");
                found = true;
                if !all {
                    continue;
                }
            }
            if matches!(
                name.as_str(),
                "if" | "then"
                    | "else"
                    | "fi"
                    | "for"
                    | "while"
                    | "until"
                    | "do"
                    | "done"
                    | "case"
                    | "esac"
                    | "function"
                    | "select"
                    | "in"
            ) && !path_only
            {
                let _ = writeln!(out, "keyword");
                found = true;
                if !all {
                    continue;
                }
            }
            if let Some(path) = find_in_path(shell, name) {
                if terse && !path_only {
                    let _ = writeln!(out, "file");
                } else {
                    let _ = writeln!(out, "{}", path.display());
                }
                found = true;
            }
            if !found {
                status = 1;
            }
            continue;
        }
        if type_mode {
            if shell.functions.contains_key(name) {
                let _ = writeln!(out, "{name} jest funkcją");
                continue;
            }
            if matches!(
                name.as_str(),
                "if" | "then"
                    | "elif"
                    | "else"
                    | "fi"
                    | "for"
                    | "while"
                    | "until"
                    | "do"
                    | "done"
                    | "case"
                    | "esac"
                    | "in"
                    | "function"
                    | "select"
                    | "{"
                    | "}"
                    | "!"
                    | "[["
                    | "]]"
            ) {
                let _ = writeln!(out, "{name} jest słowem kluczowym powłoki");
                continue;
            }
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
                let _ = writeln!(
                    err,
                    "zlom: {}: {name}: nie znaleziono",
                    if type_mode { "type" } else { "which" }
                );
                status = 1;
            }
        }
    }
    status
}

fn cmd_jobs(shell: &mut Shell, args: &[String], out: &mut dyn Write) -> i32 {
    // Powiadomienia o zakończeniu pokazujemy raz (Done znika z listy,
    // jak w bashu); Stopped/Running listujemy ze stanem.
    for note in shell.poll_jobs() {
        if note.contains("] Done") || note.contains("] Zakończone") {
            let _ = writeln!(out, "{note}");
        }
    }
    let pids_only = args.iter().any(|a| a == "-p");
    for job in &shell.jobs {
        if pids_only {
            let _ = writeln!(out, "{}", job.pid);
        } else {
            let _ = writeln!(
                out,
                "[{}] {} {} {}",
                job.id,
                job.pid,
                job.state.label(),
                job.command
            );
        }
    }
    0
}

fn find_job(shell: &mut Shell, arg: Option<&String>) -> Option<usize> {
    match arg {
        None => shell.jobs.last().map(|j| j.id),
        Some(a) => {
            if let Some(id) = a.strip_prefix('%') {
                match id {
                    "" | "+" | "%" => shell.jobs.last().map(|j| j.id),
                    "-" => shell.jobs.iter().rev().nth(1).map(|j| j.id),
                    _ => id.parse().ok().or_else(|| {
                        shell
                            .jobs
                            .iter()
                            .find(|j| j.command.starts_with(id))
                            .map(|j| j.id)
                    }),
                }
            } else {
                // goły pid
                a.parse::<u32>()
                    .ok()
                    .and_then(|pid| shell.jobs.iter().find(|j| j.pid == pid).map(|j| j.id))
            }
        }
    }
}

/// fg: terminal do grupy zadania, SIGCONT, czekaj z WUNTRACED.
/// Ponowne zatrzymanie (Ctrl-Z) zwraca zadanie na listę jako Stopped.
fn cmd_fg(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let _ = shell.poll_jobs();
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
    let job = shell.jobs.remove(pos);
    let _ = writeln!(out, "{}", job.command);
    let _ = out.flush();
    if shell.job_control && job.pgid > 0 {
        crate::sys::tcsetpgrp(0, job.pgid);
    }
    // Wznów całą grupę, gdyby zadanie było zatrzymane.
    let _ = crate::exec::sys_kill(job.signal_target(shell.shell_pgid), crate::sys::SIGCONT);
    let (status, stopped) = crate::exec::wait_for_pids(&job.remaining);
    if shell.job_control && job.pgid > 0 {
        crate::sys::tcsetpgrp(0, shell.shell_pgid);
    }
    if let Some((sig, remaining)) = stopped {
        let new_id = shell.add_stopped_job(
            job.pids.clone(),
            remaining,
            job.pgid,
            job.command.clone(),
            sig,
        );
        let _ = writeln!(out, "[{new_id}] Stopped (sygnał {sig}) {}", job.command);
        return 128 + sig;
    }
    status
}

fn cmd_wait(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let mut status = 0;
        let jobs: Vec<_> = std::mem::take(&mut shell.jobs);
        for job in jobs {
            let (code, stopped) = crate::exec::wait_for_pids(&job.remaining);
            status = code;
            if let Some((sig, remaining)) = stopped {
                // Zatrzymane zadanie wraca na listę, wait nie wisi.
                shell.add_stopped_job(job.pids, remaining, job.pgid, job.command, sig);
            }
        }
        return status;
    }
    let mut status = 0;
    for arg in args {
        if let Some(id) = find_job(shell, Some(arg)) {
            if let Some(pos) = shell.jobs.iter().position(|j| j.id == id) {
                let job = shell.jobs.remove(pos);
                let (code, stopped) = crate::exec::wait_for_pids(&job.remaining);
                status = code;
                if let Some((sig, remaining)) = stopped {
                    shell.add_stopped_job(job.pids, remaining, job.pgid, job.command, sig);
                }
                continue;
            }
        }
        // Goły pid dziecka spoza listy zadań.
        match arg.parse::<u32>() {
            Ok(pid) => status = crate::exec::waitpid_block(pid),
            Err(_) => {
                let _ = writeln!(err, "zlom: wait: {arg}: brak zadania");
                status = 127;
            }
        }
    }
    status
}

/// trap: wszystkie łapalne sygnały + EXIT i ERR.
/// `trap 'komenda' SYGNAŁ...`, `trap '' SYGNAŁ` (ignoruj),
/// `trap - SYGNAŁ` (zdejmij), `trap` / `trap -p [SYGNAŁ...]` (lista),
/// `trap -l` (lista sygnałów). Nazwy z prefiksem SIG i numery też.
fn cmd_trap(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    use crate::shell::{TrapAction, TRAP_ERR, TRAP_EXIT};

    fn trap_name(sig: i32) -> String {
        match sig {
            TRAP_EXIT => "EXIT".to_string(),
            TRAP_ERR => "ERR".to_string(),
            _ => signal_name(sig)
                .map(|name| name.to_string())
                .unwrap_or_else(|| sig.to_string()),
        }
    }
    fn print_trap(shell: &Shell, sig: i32, out: &mut dyn Write) {
        if let Some(action) = shell.traps.get(&sig) {
            let command = match action {
                TrapAction::Command(command) | TrapAction::Inherited(command) => command.as_str(),
                TrapAction::Ignore => "",
            };
            // Apostrofy w treści escapujemy jak bash ('\'').
            let quoted = command.replace('\'', "'\\''");
            let _ = writeln!(out, "trap -- '{quoted}' {}", trap_name(sig));
        }
    }
    fn parse_trap_signal(text: &str) -> Option<i32> {
        let upper = text.to_ascii_uppercase();
        let name = upper.strip_prefix("SIG").unwrap_or(&upper);
        match name {
            "EXIT" | "0" => Some(TRAP_EXIT),
            "ERR" => Some(TRAP_ERR),
            _ => signal_number(text).filter(|n| (1..=31).contains(n)),
        }
    }

    let mut args: &[String] = args;
    if args.first().map(|a| a.as_str()) == Some("--") {
        args = &args[1..];
    }
    if args.is_empty() || args[0] == "-p" {
        if args.len() > 1 {
            // trap -p SYGNAŁ...: tylko wskazane (brak = cisza, kod 0).
            let mut status = 0;
            for text in &args[1..] {
                match parse_trap_signal(text) {
                    Some(sig) => print_trap(shell, sig, out),
                    None => {
                        let _ = writeln!(err, "zlom: trap: {text}: nieprawidłowy sygnał");
                        status = 1;
                    }
                }
            }
            return status;
        }
        // Kolejność jak w bashu: EXIT, ERR, potem sygnały rosnąco.
        print_trap(shell, TRAP_EXIT, out);
        print_trap(shell, TRAP_ERR, out);
        for sig in shell.traps.keys() {
            if *sig > 0 {
                print_trap(shell, *sig, out);
            }
        }
        return 0;
    }
    if args[0] == "-l" {
        for (number, name) in SIGNALS {
            let _ = writeln!(out, "{number}) SIG{name}");
        }
        return 0;
    }
    if args.len() < 2 {
        let _ = writeln!(
            err,
            "zlom: trap: użycie: trap 'komenda' SYGNAŁ... albo trap - SYGNAŁ..."
        );
        return 2;
    }
    let action = &args[0];
    let mut status = 0;
    for text in &args[1..] {
        let Some(sig) = parse_trap_signal(text) else {
            let _ = writeln!(err, "zlom: trap: {text}: nieprawidłowy sygnał");
            status = 1;
            continue;
        };
        if action == "-" {
            shell.traps.remove(&sig);
            if sig > 0 {
                crate::sys::clear_trap_pending(sig);
                if shell.subshell_depth > 0 {
                    // Podpowłoka w tym samym procesie: SIG_DFL zabiłoby
                    // też rodzica. Handler zostaje, a check_traps
                    // emuluje zachowanie domyślne w obrębie podpowłoki;
                    // restore() przywróci dyspozycję rodzica.
                    crate::sys::install_trap_handler(sig);
                } else if shell.interactive && crate::sys::JOB_SIGNALS.contains(&sig) {
                    crate::sys::ignore_signal(sig);
                } else {
                    crate::sys::default_signal(sig);
                }
            }
        } else if action.is_empty() {
            shell.traps.insert(sig, TrapAction::Ignore);
            if sig > 0 {
                crate::sys::clear_trap_pending(sig);
                crate::sys::ignore_signal(sig);
            }
        } else {
            shell.traps.insert(sig, TrapAction::Command(action.clone()));
            if sig > 0 {
                // KILL/STOP nie da się złapać: signal() po cichu nie
                // zadziała, trap zostaje na liście jak w bashu.
                crate::sys::install_trap_handler(sig);
            }
        }
    }
    status
}

/// Sygnały: numer -> nazwa bez SIG. Linux/Android x86_64/ARM64;
/// macOS numeruje inaczej od 7 w górę (BSD) — osobna tabela niżej.
#[cfg(not(target_os = "macos"))]
const SIGNALS: &[(i32, &str)] = &[
    (1, "HUP"),
    (2, "INT"),
    (3, "QUIT"),
    (4, "ILL"),
    (5, "TRAP"),
    (6, "ABRT"),
    (7, "BUS"),
    (8, "FPE"),
    (9, "KILL"),
    (10, "USR1"),
    (11, "SEGV"),
    (12, "USR2"),
    (13, "PIPE"),
    (14, "ALRM"),
    (15, "TERM"),
    (16, "STKFLT"),
    (17, "CHLD"),
    (18, "CONT"),
    (19, "STOP"),
    (20, "TSTP"),
    (21, "TTIN"),
    (22, "TTOU"),
    (23, "URG"),
    (24, "XCPU"),
    (25, "XFSZ"),
    (26, "VTALRM"),
    (27, "PROF"),
    (28, "WINCH"),
    (29, "IO"),
    (30, "PWR"),
    (31, "SYS"),
];

/// Sygnały macOS (Darwin/BSD): BUS=10, USR1=30, USR2=31,
/// STOP=17, TSTP=18, CONT=19, CHLD=20, INFO=29.
#[cfg(target_os = "macos")]
const SIGNALS: &[(i32, &str)] = &[
    (1, "HUP"),
    (2, "INT"),
    (3, "QUIT"),
    (4, "ILL"),
    (5, "TRAP"),
    (6, "ABRT"),
    (7, "EMT"),
    (8, "FPE"),
    (9, "KILL"),
    (10, "BUS"),
    (11, "SEGV"),
    (12, "SYS"),
    (13, "PIPE"),
    (14, "ALRM"),
    (15, "TERM"),
    (16, "URG"),
    (17, "STOP"),
    (18, "TSTP"),
    (19, "CONT"),
    (20, "CHLD"),
    (21, "TTIN"),
    (22, "TTOU"),
    (23, "IO"),
    (24, "XCPU"),
    (25, "XFSZ"),
    (26, "VTALRM"),
    (27, "PROF"),
    (28, "WINCH"),
    (29, "INFO"),
    (30, "USR1"),
    (31, "USR2"),
];

fn signal_number(name: &str) -> Option<i32> {
    let upper = name.to_ascii_uppercase();
    let stripped = upper.strip_prefix("SIG").unwrap_or(&upper);
    if let Ok(number) = stripped.parse::<i32>() {
        return Some(number);
    }
    let canonical = match stripped {
        "IOT" => "ABRT",
        "CLD" => "CHLD",
        "POLL" | "LOST" => "IO",
        "UNUSED" => "SYS",
        other => other,
    };
    SIGNALS
        .iter()
        .find(|(_, n)| *n == canonical)
        .map(|(number, _)| *number)
}

fn signal_name(number: i32) -> Option<&'static str> {
    // Status wyjścia 128+n też rozpoznajemy, jak bash `kill -l 137`.
    let number = if number > 128 { number - 128 } else { number };
    SIGNALS
        .iter()
        .find(|(n, _)| *n == number)
        .map(|(_, name)| *name)
}

/// Prawdziwy builtin kill: kill(2) przez własne FFI, bez /bin/kill.
/// Obsługuje -9, -KILL, -SIGKILL, -s TERM, -n 9, -l, %zadanie, ujemny pid
/// (grupa procesów).
fn cmd_kill(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    // Windows nie ma sygnałów POSIX: działają tylko TERM/KILL
    // (TerminateProcess) i `kill -l`; reszta zgłasza jasny błąd
    // po sparsowaniu sygnału, zamiast udawać sukces.
    let mut signal: i32 = 15; // TERM
    let mut targets: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-l" | "--list" => {
                return match args.get(i + 1) {
                    None => {
                        for (number, name) in SIGNALS {
                            let _ = writeln!(out, "{number}) SIG{name}");
                        }
                        0
                    }
                    Some(value) => {
                        if let Ok(number) = value.parse::<i32>() {
                            match signal_name(number) {
                                Some(name) => {
                                    let _ = writeln!(out, "{name}");
                                    0
                                }
                                None => {
                                    let _ = writeln!(err, "zlom: kill: {value}: zły sygnał");
                                    1
                                }
                            }
                        } else {
                            match signal_number(value) {
                                Some(number) => {
                                    let _ = writeln!(out, "{number}");
                                    0
                                }
                                None => {
                                    let _ = writeln!(err, "zlom: kill: {value}: zły sygnał");
                                    1
                                }
                            }
                        }
                    }
                };
            }
            "-s" | "--signal" => {
                match args.get(i + 1).and_then(|v| signal_number(v)) {
                    Some(number) => signal = number,
                    None => {
                        let _ = writeln!(err, "zlom: kill: brak/zły sygnał po -s");
                        return 2;
                    }
                }
                i += 2;
            }
            "-n" => {
                match args.get(i + 1).and_then(|v| v.parse::<i32>().ok()) {
                    Some(number) => signal = number,
                    None => {
                        let _ = writeln!(err, "zlom: kill: brak numeru sygnału po -n");
                        return 2;
                    }
                }
                i += 2;
            }
            "--" => {
                targets.extend(args[i + 1..].iter().cloned());
                break;
            }
            _ if arg.starts_with('-') && arg.len() > 1 && targets.is_empty() => {
                match signal_number(&arg[1..]) {
                    Some(number) => signal = number,
                    None => {
                        let _ = writeln!(err, "zlom: kill: {arg}: zły sygnał");
                        return 2;
                    }
                }
                i += 1;
            }
            _ => {
                targets.push(arg.clone());
                i += 1;
            }
        }
    }
    if targets.is_empty() {
        let _ = writeln!(
            err,
            "zlom: kill: brak pid (użycie: kill [-sygnał] pid|%id...)"
        );
        return 2;
    }
    if !crate::os::capabilities().posix_signals
        && signal != crate::sys::SIGTERM
        && signal != crate::sys::SIGKILL
        && signal != 0
    {
        let _ = writeln!(
            err,
            "zlom: kill: sygnał {signal} niedostępny na Windows \
             (działają tylko TERM/KILL przez TerminateProcess)"
        );
        return 1;
    }
    let mut status = 0;
    for target in &targets {
        let pid: i32 = if let Some(job_spec) = target.strip_prefix('%') {
            match resolve_job_target(shell, job_spec) {
                Some(pid) => pid,
                None => {
                    let _ = writeln!(err, "zlom: kill: {target}: brak zadania");
                    status = 1;
                    continue;
                }
            }
        } else {
            match target.parse::<i32>() {
                Ok(pid) => pid,
                Err(_) => {
                    let _ = writeln!(err, "zlom: kill: {target}: zły pid");
                    status = 1;
                    continue;
                }
            }
        };
        // `kill $BASHPID` w podpowłoce wykonywanej w tym samym
        // procesie: numer jest umowny, więc sygnał emulujemy —
        // trap podpowłoki albo jej zakończenie jak w bashu.
        let bashpid = shell
            .get_var("BASHPID")
            .and_then(|value| value.parse::<i32>().ok());
        if shell.subshell_depth > 0 && bashpid == Some(pid) && pid != shell.pid {
            if signal != 0 {
                shell.subshell_signal = Some(signal);
                crate::sys::raise_trap_pending(signal);
            }
            continue;
        }
        if let Err(errno) = crate::exec::sys_kill(pid, signal) {
            let reason = match errno {
                1 => "brak uprawnień",
                3 => "nie ma takiego procesu",
                22 => "zły sygnał",
                _ => "błąd kill(2)",
            };
            let _ = writeln!(err, "zlom: kill: {target}: {reason}");
            status = 1;
        }
    }
    status
}

fn resolve_job_pid(shell: &Shell, spec: &str) -> Option<u32> {
    match spec {
        "" | "+" | "%" => shell.jobs.last().map(|j| j.pid),
        "-" => shell.jobs.iter().rev().nth(1).map(|j| j.pid),
        _ => {
            if let Ok(id) = spec.parse::<usize>() {
                shell.jobs.iter().find(|j| j.id == id).map(|j| j.pid)
            } else {
                // %tekst — zadanie, którego komenda zaczyna się od tekstu.
                shell
                    .jobs
                    .iter()
                    .find(|j| j.command.starts_with(spec))
                    .map(|j| j.pid)
            }
        }
    }
}

/// Cel kill %id: cała grupa procesów zadania (-pgid), gdy własna.
fn resolve_job_target(shell: &Shell, spec: &str) -> Option<i32> {
    let pid = resolve_job_pid(shell, spec)?;
    shell
        .jobs
        .iter()
        .find(|j| j.pid == pid)
        .map(|job| job.signal_target(shell.shell_pgid))
}

fn cmd_bg(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if !crate::os::capabilities().job_control {
        let _ = writeln!(
            err,
            "{}",
            crate::os::unsupported_message("bg (job control/SIGCONT)")
        );
        return 1;
    }
    let _ = shell.poll_jobs();
    let spec = args
        .first()
        .map(|a| a.strip_prefix('%').unwrap_or(a))
        .unwrap_or("+");
    match resolve_job_pid(shell, spec) {
        Some(pid) => {
            if let Some(job) = shell.jobs.iter_mut().find(|j| j.pid == pid) {
                let target = job.signal_target(shell.shell_pgid);
                let _ = crate::exec::sys_kill(target, crate::sys::SIGCONT);
                job.state = crate::shell::JobState::Running;
                job.notified = true;
                let _ = writeln!(out, "[{}] {} &", job.id, job.command);
            }
            0
        }
        None => {
            let _ = writeln!(err, "zlom: bg: brak zadania");
            1
        }
    }
}

fn cmd_disown(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    if args.is_empty() || args.iter().any(|a| a == "-a") {
        shell.jobs.clear();
        return 0;
    }
    let mut status = 0;
    for arg in args {
        let spec = arg.strip_prefix('%').unwrap_or(arg);
        match resolve_job_pid(shell, spec) {
            Some(pid) => shell.jobs.retain(|j| j.pid != pid),
            None => {
                let _ = writeln!(err, "zlom: disown: {arg}: brak zadania");
                status = 1;
            }
        }
    }
    status
}

// ---------------------------------------------------------------------------
// set / unset / shift / return / break / continue / let
// ---------------------------------------------------------------------------

fn cmd_set(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if args.is_empty() {
        for (key, value) in &shell.vars {
            let _ = writeln!(out, "{key}={value}");
        }
        for (name, array) in &shell.arrays {
            let elems: Vec<String> = array.values().cloned().collect();
            let _ = writeln!(out, "{name}=({})", elems.join(" "));
        }
        for (name, map) in &shell.assoc {
            let elems: Vec<String> = map
                .iter()
                .map(|(key, value)| format!("[{key}]={value}"))
                .collect();
            let _ = writeln!(out, "{name}=({})", elems.join(" "));
        }
        for (name, target) in &shell.namerefs {
            let _ = writeln!(out, "{name} -> {target}");
        }
        return 0;
    }
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            let positional: Vec<String> = args[i + 1..].to_vec();
            *shell.positional_mut() = positional;
            return 0;
        }
        if (arg.starts_with('-') || arg.starts_with('+')) && arg.len() > 1 {
            let enable = arg.starts_with('-');
            let flags = &arg[1..];
            if flags == "o" {
                match args.get(i + 1) {
                    None => {
                        // Lista opcji.
                        for (name, value) in [
                            ("errexit", shell.errexit),
                            ("nounset", shell.nounset),
                            ("xtrace", shell.xtrace),
                            ("pipefail", shell.pipefail),
                        ] {
                            if enable {
                                let _ =
                                    writeln!(out, "{name}\t{}", if value { "on" } else { "off" });
                            } else {
                                let _ =
                                    writeln!(out, "set {}o {name}", if value { "-" } else { "+" });
                            }
                        }
                        return 0;
                    }
                    Some(option) => {
                        match option.as_str() {
                            "errexit" => shell.errexit = enable,
                            "nounset" => shell.nounset = enable,
                            "xtrace" => shell.xtrace = enable,
                            "pipefail" => shell.pipefail = enable,
                            _ => {
                                let _ = writeln!(err, "zlom: set: {option}: nieznana opcja");
                                return 2;
                            }
                        }
                        i += 2;
                        continue;
                    }
                }
            }
            for flag in flags.chars() {
                match flag {
                    'e' => shell.errexit = enable,
                    'u' => shell.nounset = enable,
                    'x' => shell.xtrace = enable,
                    _ => {
                        let _ = writeln!(err, "zlom: set: -{flag}: nieznana opcja");
                        return 2;
                    }
                }
            }
            i += 1;
            continue;
        }
        // Gołe argumenty ustawiają parametry pozycyjne, jak w bashu.
        *shell.positional_mut() = args[i..].to_vec();
        return 0;
    }
    0
}

fn cmd_unset(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    let mut function_mode = false;
    let mut nameref_mode = false;
    let mut status = 0;
    for arg in args {
        // Flagi też łączone: -n, -v, -f, -nv.
        if arg.len() > 1
            && arg.starts_with('-')
            && arg[1..].chars().all(|c| matches!(c, 'f' | 'v' | 'n'))
        {
            for flag in arg[1..].chars() {
                match flag {
                    'f' => function_mode = true,
                    'v' => function_mode = false,
                    'n' => nameref_mode = true,
                    _ => unreachable!(),
                }
            }
            continue;
        }
        let name = arg.as_str();
        if function_mode {
            shell.functions.remove(name);
            continue;
        }
        if nameref_mode {
            // unset -n ref: usuwa sam nameref, cel zostaje.
            shell.namerefs.remove(name);
            continue;
        }
        // unset arr[i] / unset map[klucz] / unset arr[@]
        if let Some(open) = name.find('[') {
            if name.ends_with(']') {
                let var = &name[..open];
                let index_text = &name[open + 1..name.len() - 1];
                if index_text == "@" || index_text == "*" {
                    shell.unset_var(var);
                    continue;
                }
                if shell.is_assoc(var) {
                    let resolved = shell.resolve_name(var);
                    if let Some(map) = shell.assoc.get_mut(&resolved) {
                        map.remove(index_text);
                    }
                    continue;
                }
                match crate::arith::eval(shell, index_text) {
                    Ok(index) => {
                        let resolved = shell.resolve_name(var);
                        if let Some(idx) = crate::arith::resolve_index(shell, &resolved, index) {
                            if let Some(array) = shell.arrays.get_mut(&resolved) {
                                array.remove(&idx);
                            }
                        }
                    }
                    Err(msg) => {
                        let _ = writeln!(err, "zlom: unset: {msg}");
                        status = 1;
                    }
                }
                continue;
            }
        }
        if shell.readonly.contains(name) {
            let _ = writeln!(err, "zlom: unset: {name}: zmienna tylko do odczytu");
            status = 1;
            continue;
        }
        if shell.namerefs.contains_key(name) {
            // unset ref bez -n usuwa CEL namerefa, nameref zostaje
            // (jak w bashu); unset -n ref usuwa sam nameref.
            let target = shell.namerefs.get(name).cloned().unwrap_or_default();
            let (target_name, subscript) = crate::shell::parse_nameref_target(&target);
            match subscript {
                Some(subscript) => {
                    let resolved = shell.resolve_name(&target_name);
                    if let Some(map) = shell.assoc.get_mut(&resolved) {
                        map.remove(&subscript);
                    } else if let Ok(index) = subscript.parse::<usize>() {
                        if let Some(array) = shell.arrays.get_mut(&resolved) {
                            array.remove(&index);
                        }
                    }
                }
                None => {
                    let resolved = shell.resolve_name(name);
                    if resolved != name {
                        shell.vars.remove(&resolved);
                        shell.arrays.remove(&resolved);
                        shell.assoc.remove(&resolved);
                        shell.exported.remove(&resolved);
                    }
                }
            }
            continue;
        }
        shell.unset_var(name);
        // Bez -f/-v bash usuwa też funkcję o tej nazwie, gdy
        // nie ma zmiennej.
        if !shell.is_set(name) {
            shell.functions.remove(name);
        }
    }
    status
}

fn cmd_shift(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    let count: usize = match args.first() {
        None => 1,
        Some(arg) => match arg.parse() {
            Ok(n) => n,
            Err(_) => {
                let _ = writeln!(err, "zlom: shift: {arg}: nieprawidłowa liczba");
                return 1;
            }
        },
    };
    let positional = shell.positional_mut();
    if count > positional.len() {
        // Jak bash: za duży shift to cichy kod 1, bez komunikatu.
        return 1;
    }
    positional.drain(..count);
    0
}

fn cmd_return(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    if shell.frames.is_empty() {
        let _ = writeln!(
            err,
            "zlom: return: można wracać tylko z funkcji albo source"
        );
        return 2;
    }
    let code = match args.first() {
        None => shell.last_status,
        Some(arg) => match arg.parse::<i32>() {
            Ok(code) => code,
            Err(_) => {
                let _ = writeln!(err, "zlom: return: {arg}: nieprawidłowy kod");
                return 2;
            }
        },
    };
    shell.flow = crate::shell::Flow::Return(code);
    code
}

fn cmd_break_continue(
    shell: &mut Shell,
    args: &[String],
    err: &mut dyn Write,
    is_break: bool,
) -> i32 {
    let name = if is_break { "break" } else { "continue" };
    if shell.loop_depth == 0 {
        let _ = writeln!(err, "zlom: {name}: ma sens tylko w pętli for/while/until");
        return 0;
    }
    let levels: usize = match args.first() {
        None => 1,
        Some(arg) => match arg.parse::<usize>() {
            Ok(n) if n >= 1 => n,
            _ => {
                let _ = writeln!(err, "zlom: {name}: {arg}: nieprawidłowa liczba");
                return 1;
            }
        },
    };
    shell.flow = if is_break {
        crate::shell::Flow::Break(levels)
    } else {
        crate::shell::Flow::Continue(levels)
    };
    0
}

fn cmd_let(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let _ = writeln!(err, "zlom: let: brak wyrażenia");
        return 1;
    }
    let mut last = 0;
    for arg in args {
        match crate::arith::eval(shell, arg) {
            Ok(value) => last = value,
            Err(msg) => {
                let _ = writeln!(err, "zlom: let: {msg}");
                return 1;
            }
        }
    }
    if last != 0 {
        0
    } else {
        1
    }
}

fn cmd_env(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut env: Vec<(String, String)> = shell.child_env();
    let mut i = 0;
    if args.get(i).map(|s| s.as_str()) == Some("-i") {
        env.clear();
        i += 1;
    }
    while i < args.len() {
        match args[i].split_once('=') {
            Some((name, value)) if crate::lexer::is_valid_name(name) => {
                env.retain(|(k, _)| k != name);
                env.push((name.to_string(), value.to_string()));
                i += 1;
            }
            _ => break,
        }
    }
    if i >= args.len() {
        for (key, value) in &env {
            let _ = writeln!(out, "{key}={value}");
        }
        return 0;
    }
    let effective_path = env
        .iter()
        .rev()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.as_str())
        .unwrap_or("");
    let resolved = if args[i].contains('/') {
        Some(PathBuf::from(&args[i]))
    } else {
        crate::secure_io::resolve_program(&args[i], effective_path)
    };
    let Some(resolved) = resolved else {
        let _ = writeln!(err, "zlom: env: {}: nie znaleziono komendy", args[i]);
        return 127;
    };
    let mut command = std::process::Command::new(&resolved);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                crate::sys::reset_child_signals();
                Ok(())
            });
        }
    }
    command.args(&args[i + 1..]);
    command.env_clear();
    for (key, value) in &env {
        command.env(key, value);
    }
    match command.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            let _ = writeln!(err, "zlom: env: {}: {e}", args[i]);
            127
        }
    }
}

fn cmd_umask(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    #[cfg(unix)]
    {
        extern "C" {
            fn umask(mask: u32) -> u32;
        }
        match args.first() {
            None => {
                let current = unsafe { umask(0) };
                unsafe { umask(current) };
                let _ = writeln!(out, "{current:04o}");
                0
            }
            Some(arg) => match u32::from_str_radix(arg, 8) {
                Ok(mask) => {
                    unsafe { umask(mask) };
                    0
                }
                Err(_) => {
                    let _ = writeln!(err, "zlom: umask: {arg}: nieprawidłowa maska");
                    1
                }
            },
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (args, out, err);
        1
    }
}

// ---------------------------------------------------------------------------
// read
// ---------------------------------------------------------------------------

/// `read [-r] [-s] [-t sekundy] [-p prompt] [-a tablica] [-d delim]
/// [-n|-N liczba] [-u fd] [nazwa...]` — czyta ze stdin (fd 0, więc
/// działa z przekierowaniem,
/// here-stringiem i w pętli `while read x; do ...; done < plik`).
///
/// W potoku (`echo hi | read x`) builtin działa na migawce stanu jak
/// podpowłoka w bashu, więc x nie zostaje w powłoce — użyj
/// `read x <<< "hi"` albo `{ read x; ...; }` w potoku, gdy wartość
/// ma zostać. Prompt `-p` idzie na stderr zawsze (bash tylko na tty;
/// tu świadomie zawsze, żeby działał też w skryptach i testach).
/// `-s` wyłącza echo terminala na czas czytania (termios przez własne
/// FFI; poza tty bez efektu). `-t SEKUNDY` (też ułamek) ogranicza czas
/// oczekiwania przez poll(2): po przekroczeniu status 142 (>128 jak
/// w bashu), a częściowo wczytane dane trafiają do zmiennych.
fn cmd_read(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    let mut raw = false;
    let mut silent = false;
    let mut timeout_secs: Option<f64> = None;
    let mut prompt: Option<String> = None;
    let mut array_name: Option<String> = None;
    let mut delimiter = b'\n';
    let mut max_chars: Option<usize> = None;
    let mut fd: i32 = 0;
    let mut names: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if names.is_empty() && arg.starts_with('-') && arg.len() > 1 && arg != "-" {
            let flags: Vec<char> = arg[1..].chars().collect();
            let mut j = 0;
            let mut consumed_next = false;
            while j < flags.len() {
                match flags[j] {
                    'r' => raw = true,
                    's' => silent = true,
                    'p' | 'a' | 'd' | 'n' | 'N' | 'u' | 't' => {
                        // Wartość: reszta tego argumentu albo następny.
                        let rest: String = flags[j + 1..].iter().collect();
                        let value = if !rest.is_empty() {
                            rest
                        } else {
                            match args.get(i + 1) {
                                Some(value) => {
                                    consumed_next = true;
                                    value.clone()
                                }
                                None => {
                                    let _ =
                                        writeln!(err, "zlom: read: -{} wymaga argumentu", flags[j]);
                                    return 2;
                                }
                            }
                        };
                        match flags[j] {
                            'p' => prompt = Some(value),
                            'a' => array_name = Some(value),
                            'd' => {
                                delimiter = value.bytes().next().unwrap_or(0);
                            }
                            'n' | 'N' => match value.parse::<usize>() {
                                Ok(n) => max_chars = Some(n),
                                Err(_) => {
                                    let _ =
                                        writeln!(err, "zlom: read: {value}: nieprawidłowa liczba");
                                    return 2;
                                }
                            },
                            'u' => match value.parse::<i32>() {
                                Ok(n) => fd = n,
                                Err(_) => {
                                    let _ = writeln!(err, "zlom: read: {value}: nieprawidłowy fd");
                                    return 2;
                                }
                            },
                            't' => match value.parse::<f64>() {
                                Ok(secs) if secs >= 0.0 => timeout_secs = Some(secs),
                                _ => {
                                    let _ =
                                        writeln!(err, "zlom: read: {value}: nieprawidłowy timeout");
                                    return 2;
                                }
                            },
                            _ => unreachable!(),
                        }
                        break;
                    }
                    other => {
                        let _ = writeln!(err, "zlom: read: -{other}: nieznana opcja");
                        return 2;
                    }
                }
                j += 1;
            }
            i += if consumed_next { 2 } else { 1 };
            continue;
        }
        names.push(arg.clone());
        i += 1;
    }

    if let Some(prompt) = &prompt {
        let _ = write!(err, "{prompt}");
        let _ = err.flush();
    }

    // read -s: echo terminala wyłączone do końca czytania
    // (strażnik przywraca termios przy dropie, też przy return).
    let _echo_guard = if silent { EchoGuard::disable(fd) } else { None };
    let deadline = timeout_secs
        .map(|secs| std::time::Instant::now() + std::time::Duration::from_secs_f64(secs));
    // read -t 0: nie czyta, tylko sprawdza, czy dane są dostępne.
    let mut status_override: Option<i32> = None;
    if timeout_secs == Some(0.0) {
        status_override = Some(if fd_readable(fd, 0) { 0 } else { 142 });
    }

    // Czytaj bajt po bajcie do delimitera / EOF / limitu znaków.
    // Bez -r ukośnik chroni następny znak (i łączy linie przez \<newline>).
    let mut chars: Vec<(char, bool)> = Vec::new(); // (znak, chroniony)
    let mut read_overflow = false;
    let mut got_delimiter = false;
    let mut timed_out = false;
    let mut pending_bytes: Vec<u8> = Vec::new();
    while status_override.is_none() {
        let hard_max = max_chars.unwrap_or(16 * 1024 * 1024).min(16 * 1024 * 1024);
        if chars.len() >= hard_max {
            if max_chars.is_some_and(|max| max <= hard_max) {
                got_delimiter = true;
            } else {
                read_overflow = true;
            }
            break;
        }
        let byte = match read_byte_deadline(fd, deadline) {
            ReadByte::Byte(byte) => byte,
            ReadByte::Eof => break,
            ReadByte::Timeout => {
                timed_out = true;
                break;
            }
        };
        if byte == delimiter && pending_bytes.is_empty() {
            got_delimiter = true;
            break;
        }
        if !raw && byte == b'\\' && pending_bytes.is_empty() {
            match read_byte_deadline(fd, deadline) {
                ReadByte::Eof => {
                    chars.push(('\\', false));
                    break;
                }
                ReadByte::Timeout => {
                    timed_out = true;
                    break;
                }
                ReadByte::Byte(b'\n') if delimiter == b'\n' => {
                    // Kontynuacja linii: nic nie dopisujemy.
                    continue;
                }
                ReadByte::Byte(escaped) => {
                    // Chroniony znak (też bajt UTF-8 — uproszczenie:
                    // chronimy tylko ASCII, reszta idzie normalnie).
                    if escaped < 0x80 {
                        chars.push((escaped as char, true));
                        continue;
                    }
                    pending_bytes.push(escaped);
                    continue;
                }
            }
        }
        pending_bytes.push(byte);
        // Dekoduj kompletne znaki UTF-8 z bufora.
        match std::str::from_utf8(&pending_bytes) {
            Ok(text) => {
                for c in text.chars() {
                    chars.push((c, false));
                }
                pending_bytes.clear();
            }
            Err(e) if e.error_len().is_some() => {
                // Nieprawidłowy bajt: zachowaj jako znak zastępczy.
                chars.push(('\u{fffd}', false));
                pending_bytes.clear();
            }
            Err(_) => {
                // Niekompletna sekwencja: czekaj na kolejne bajty.
                if pending_bytes.len() > 4 {
                    chars.push(('\u{fffd}', false));
                    pending_bytes.clear();
                }
            }
        }
    }
    if !pending_bytes.is_empty() {
        for c in String::from_utf8_lossy(&pending_bytes).chars() {
            chars.push((c, false));
        }
    }

    if read_overflow {
        let _ = writeln!(err, "zlom: read: wejście przekracza limit 16 MiB");
    }
    let status = match status_override {
        Some(status) => status,
        None if read_overflow => 1,
        None if timed_out => 142,
        None if got_delimiter => 0,
        None => 1,
    };
    let ifs = crate::expand::ifs_chars(shell);

    if let Some(array_name) = array_name {
        if !crate::lexer::is_valid_name(&array_name) {
            let _ = writeln!(err, "zlom: read: {array_name}: nieprawidłowa nazwa");
            return 2;
        }
        let fields = split_read_fields(&chars, &ifs, usize::MAX);
        shell.set_array(&array_name, fields);
        return status;
    }

    if names.is_empty() {
        // REPLY: cała linia bez przycinania, jak w bashu.
        let line: String = chars.iter().map(|(c, _)| *c).collect();
        shell.set_var("REPLY", &line, false);
        return status;
    }

    for name in &names {
        if !crate::lexer::is_valid_name(name) {
            let _ = writeln!(err, "zlom: read: {name}: nieprawidłowa nazwa");
            return 2;
        }
    }
    let fields = split_read_fields(&chars, &ifs, names.len());
    for (idx, name) in names.iter().enumerate() {
        let value = fields.get(idx).cloned().unwrap_or_default();
        let export = shell.exported.contains(name);
        shell.set_var(name, &value, export);
    }
    status
}

enum ReadByte {
    Byte(u8),
    Eof,
    Timeout,
}

/// Jeden bajt z fd z opcjonalnym deadline (poll(2) przez własne FFI).
fn read_byte_deadline(fd: i32, deadline: Option<std::time::Instant>) -> ReadByte {
    if let Some(deadline) = deadline {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return ReadByte::Timeout;
        }
        // Zaokrąglenie w górę: poll nie może wrócić przed deadline
        // tylko przez ucięcie milisekund.
        let timeout_ms = (remaining.as_millis() + 1).min(i32::MAX as u128) as i32;
        if !fd_readable(fd, timeout_ms) {
            // poll zwrócił 0 (timeout) albo błąd inny niż EINTR;
            // rozróżniamy po czasie: przed deadline to błąd/EOF.
            if std::time::Instant::now() >= deadline {
                return ReadByte::Timeout;
            }
            return ReadByte::Eof;
        }
    }
    match crate::exec::read_fd_byte(fd) {
        Some(byte) => ReadByte::Byte(byte),
        None => ReadByte::Eof,
    }
}

/// poll(2): czy fd jest czytelny w ciągu timeout_ms (też POLLHUP —
/// wtedy read zwróci resztę danych albo EOF).
fn fd_readable(fd: i32, timeout_ms: i32) -> bool {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct PollFd {
            fd: i32,
            events: i16,
            revents: i16,
        }
        extern "C" {
            #[link_name = "poll"]
            fn poll_ffi(fds: *mut std::ffi::c_void, nfds: u64, timeout: i32) -> i32;
            #[cfg(target_os = "android")]
            fn __errno() -> *mut i32;
            #[cfg(not(target_os = "android"))]
            fn __errno_location() -> *mut i32;
        }
        const POLLIN: i16 = 0x1;
        const POLLHUP: i16 = 0x10;
        const POLLERR: i16 = 0x8;
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms.max(0) as u64);
        loop {
            let mut pfd = PollFd {
                fd,
                events: POLLIN,
                revents: 0,
            };
            let remaining = (deadline
                .saturating_duration_since(std::time::Instant::now())
                .as_millis()
                + 1)
            .min(i32::MAX as u128) as i32;
            let result = unsafe {
                poll_ffi(
                    &mut pfd as *mut PollFd as *mut std::ffi::c_void,
                    1,
                    remaining,
                )
            };
            if result > 0 {
                return pfd.revents & (POLLIN | POLLHUP | POLLERR) != 0;
            }
            if result == 0 {
                return false;
            }
            // EINTR: ponów z pozostałym czasem.
            let errno = unsafe {
                #[cfg(target_os = "android")]
                {
                    *__errno()
                }
                #[cfg(not(target_os = "android"))]
                {
                    *__errno_location()
                }
            };
            if errno != 4 {
                return false;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (fd, timeout_ms);
        true
    }
}

/// Strażnik `read -s`: wyłącza ECHO w termios fd (tylko tty),
/// przywraca oryginał przy dropie. Własne FFI, jak w sys.rs
/// (c_lflag pod offsetem 12, ECHO=0x8 — Linux/Android zgodne).
struct EchoGuard {
    fd: i32,
    // AlignedBuf: libc pisze pola u32, [u8; N] ma wyrównanie 1.
    original: crate::sys::AlignedBuf,
}

impl EchoGuard {
    fn disable(fd: i32) -> Option<EchoGuard> {
        #[cfg(unix)]
        {
            if !crate::sys::isatty(fd) {
                return None;
            }
            extern "C" {
                fn tcgetattr(fd: i32, termios: *mut u8) -> i32;
                fn tcsetattr(fd: i32, action: i32, termios: *const u8) -> i32;
            }
            let mut original = crate::sys::AlignedBuf([0u8; 128]);
            if unsafe { tcgetattr(fd, original.0.as_mut_ptr()) } != 0 {
                return None;
            }
            let mut modified = crate::sys::AlignedBuf(original.0);
            let lflag = u32::from_ne_bytes([
                modified.0[12],
                modified.0[13],
                modified.0[14],
                modified.0[15],
            ]) & !0x8; // ECHO
            modified.0[12..16].copy_from_slice(&lflag.to_ne_bytes());
            if unsafe { tcsetattr(fd, 0, modified.0.as_ptr()) } != 0 {
                return None;
            }
            Some(EchoGuard { fd, original })
        }
        #[cfg(not(unix))]
        {
            let _ = fd;
            None
        }
    }
}

impl Drop for EchoGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            extern "C" {
                fn tcsetattr(fd: i32, action: i32, termios: *const u8) -> i32;
            }
            tcsetattr(self.fd, 0, self.original.0.as_ptr());
        }
    }
}

/// Dzieli wczytaną linię po IFS na co najwyżej `max_fields` pól:
/// ostatnie pole dostaje resztę linii (z wewnętrznymi separatorami),
/// brzegowy biały IFS jest przycinany. Znaki chronione `\` nie dzielą.
fn split_read_fields(chars: &[(char, bool)], ifs: &[char], max_fields: usize) -> Vec<String> {
    let is_ifs = |c: char, escaped: bool| !escaped && ifs.contains(&c);
    let is_ifs_ws =
        |c: char, escaped: bool| !escaped && ifs.contains(&c) && matches!(c, ' ' | '\t' | '\n');
    let mut fields = Vec::new();
    let mut i = 0;
    // Pomiń wiodący biały IFS.
    while i < chars.len() && is_ifs_ws(chars[i].0, chars[i].1) {
        i += 1;
    }
    while i < chars.len() && fields.len() + 1 < max_fields {
        let mut field = String::new();
        while i < chars.len() && !is_ifs(chars[i].0, chars[i].1) {
            field.push(chars[i].0);
            i += 1;
        }
        fields.push(field);
        // Separator: biały IFS zwija się; jeden twardy znak IFS też zjada
        // otaczający biały IFS. Kolejne twarde separatory dają puste pola.
        let mut saw_hard = false;
        while i < chars.len() && is_ifs(chars[i].0, chars[i].1) {
            if is_ifs_ws(chars[i].0, chars[i].1) {
                i += 1;
            } else if !saw_hard {
                saw_hard = true;
                i += 1;
            } else {
                break;
            }
        }
        if i >= chars.len() {
            return fields;
        }
    }
    if i < chars.len() || fields.len() < max_fields {
        // Ostatnie pole: reszta bez końcowego białego IFS.
        let mut end = chars.len();
        while end > i && is_ifs_ws(chars[end - 1].0, chars[end - 1].1) {
            end -= 1;
        }
        let field: String = chars[i..end].iter().map(|(c, _)| *c).collect();
        if !field.is_empty() || fields.is_empty() {
            fields.push(field);
        }
    }
    fields
}

// ---------------------------------------------------------------------------
// printf
// ---------------------------------------------------------------------------

/// `printf %q`: cytowanie jak w bashu — znaki bezpieczne bez zmian,
/// reszta z ukośnikiem, znaki sterujące w formie $'...'.
fn quote_bash_q(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    if arg.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f) {
        let mut out = String::from("$'");
        for c in arg.chars() {
            match c {
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                '\\' => out.push_str("\\\\"),
                '\'' => out.push_str("\\'"),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                    out.push_str(&format!("\\x{:02x}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    let mut out = String::new();
    for (index, c) in arg.chars().enumerate() {
        let safe = c.is_ascii_alphanumeric()
            || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
            || (c == '~' && index > 0)
            || (c == '#' && index > 0);
        if !safe {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `printf format [argumenty]` — %s %d %i %x %X %o %c %f %e %g %b %q %%,
/// szerokość/precyzja (%-10s, %05d, %.2f), format powtarza się dla
/// kolejnych argumentów, sekwencje \n \t itd. w formacie.
fn cmd_printf(shell: &mut Shell, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let (target_var, args) = if args.first().map(|s| s.as_str()) == Some("-v") {
        match args.get(1) {
            Some(name) => (Some(name.clone()), &args[2..]),
            None => {
                let _ = writeln!(err, "zlom: printf: -v wymaga nazwy zmiennej");
                return 2;
            }
        }
    } else {
        (None, args)
    };
    let format = match args.first() {
        Some(format) => format.clone(),
        None => {
            let _ = writeln!(err, "zlom: printf: brak formatu");
            return 2;
        }
    };
    let values = &args[1..];
    let mut arg_index = 0usize;
    let mut status = 0;
    let mut result = String::new();
    loop {
        let (text, consumed, cycle_status) = printf_cycle(&format, values, &mut arg_index, err);
        if result.len().saturating_add(text.len()) > 16 * 1024 * 1024 {
            let _ = writeln!(err, "zlom: printf: wyjście przekracza limit 16 MiB");
            return 1;
        }
        result.push_str(&text);
        if cycle_status != 0 {
            status = cycle_status;
        }
        if arg_index >= values.len() || consumed == 0 {
            break;
        }
    }
    match target_var {
        Some(name) => {
            // printf -v zmienna / -v 'map[klucz]' / -v 'arr[i]';
            // zapis przez nameref trafia do celu (set_var).
            if let Some(open) = name.find('[') {
                if name.ends_with(']') {
                    let var = &name[..open];
                    let subscript = &name[open + 1..name.len() - 1];
                    if shell.is_assoc(var) {
                        shell.set_assoc_elem(var, subscript, &result);
                    } else if let Ok(index) = subscript.parse::<usize>() {
                        shell.set_array_elem(var, index, &result);
                    } else {
                        let _ = writeln!(err, "zlom: printf: {name}: nieprawidłowy indeks");
                        return 2;
                    }
                } else {
                    let _ = writeln!(err, "zlom: printf: {name}: nieprawidłowa nazwa");
                    return 2;
                }
            } else if crate::lexer::is_valid_name(&name) {
                let export = shell.exported.contains(&name);
                shell.set_var(&name, &result, export);
            } else {
                let _ = writeln!(err, "zlom: printf: {name}: nieprawidłowa nazwa");
                return 2;
            }
        }
        None => {
            let _ = write!(out, "{result}");
            let _ = out.flush();
        }
    }
    status
}

fn printf_cycle(
    format: &str,
    values: &[String],
    arg_index: &mut usize,
    err: &mut dyn Write,
) -> (String, usize, i32) {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut consumed = 0usize;
    let mut status = 0;
    let mut i = 0;
    let next_arg = |arg_index: &mut usize, consumed: &mut usize| -> String {
        let value = values.get(*arg_index).cloned().unwrap_or_default();
        if *arg_index < values.len() {
            *arg_index += 1;
            *consumed += 1;
        }
        value
    };
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                let (text, next) = printf_escape(&chars, i);
                out.push_str(&text);
                i = next;
            }
            '%' => {
                if chars.get(i + 1) == Some(&'%') {
                    out.push('%');
                    i += 2;
                    continue;
                }
                // Specyfikacja: %[flagi][szerokość][.precyzja]konwersja
                let mut j = i + 1;
                let mut flags = String::new();
                while j < chars.len() && matches!(chars[j], '-' | '+' | ' ' | '#' | '0') {
                    flags.push(chars[j]);
                    j += 1;
                }
                let mut width_text = String::new();
                if j < chars.len() && chars[j] == '*' {
                    let width_arg = next_arg(arg_index, &mut consumed);
                    width_text = width_arg.trim().to_string();
                    j += 1;
                } else {
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        width_text.push(chars[j]);
                        j += 1;
                    }
                }
                let mut precision: Option<usize> = None;
                if j < chars.len() && chars[j] == '.' {
                    j += 1;
                    if j < chars.len() && chars[j] == '*' {
                        let precision_arg = next_arg(arg_index, &mut consumed);
                        precision = precision_arg.trim().parse().ok();
                        j += 1;
                    } else {
                        let mut precision_text = String::new();
                        while j < chars.len() && chars[j].is_ascii_digit() {
                            precision_text.push(chars[j]);
                            j += 1;
                        }
                        precision = precision_text.parse().ok().or(Some(0));
                    }
                }
                let conversion = match chars.get(j) {
                    Some(&c) => c,
                    None => {
                        out.push('%');
                        break;
                    }
                };
                j += 1;
                let arg = next_arg(arg_index, &mut consumed);
                let formatted = format_printf_arg(
                    conversion,
                    &arg,
                    &flags,
                    width_text.parse::<i64>().unwrap_or(0),
                    precision,
                    err,
                    &mut status,
                );
                out.push_str(&formatted);
                i = j;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    (out, consumed, status)
}

fn printf_escape(chars: &[char], i: usize) -> (String, usize) {
    // chars[i] == '\\'
    match chars.get(i + 1) {
        None => ("\\".to_string(), i + 1),
        Some(&c) => {
            let simple = match c {
                'n' => Some("\n"),
                't' => Some("\t"),
                'r' => Some("\r"),
                'a' => Some("\x07"),
                'b' => Some("\x08"),
                'e' => Some("\x1b"),
                'f' => Some("\x0c"),
                'v' => Some("\x0b"),
                '\\' => Some("\\"),
                '\'' => Some("'"),
                '"' => Some("\""),
                '?' => Some("?"),
                _ => None,
            };
            if let Some(text) = simple {
                return (text.to_string(), i + 2);
            }
            if c == 'x' {
                let mut j = i + 2;
                let mut value = 0u32;
                let mut digits = 0;
                while j < chars.len() && digits < 2 {
                    match chars[j].to_digit(16) {
                        Some(d) => {
                            value = value * 16 + d;
                            digits += 1;
                            j += 1;
                        }
                        None => break,
                    }
                }
                if digits > 0 {
                    return (char::from_u32(value).unwrap_or('\u{fffd}').to_string(), j);
                }
            }
            if c.is_ascii_digit() && c != '8' && c != '9' {
                // \0ooo albo \ooo
                let mut j = i + 1;
                let mut value = 0u32;
                let mut digits = 0;
                while j < chars.len() && digits < 4 {
                    match chars[j].to_digit(8) {
                        Some(d) => {
                            value = value * 8 + d;
                            digits += 1;
                            j += 1;
                        }
                        None => break,
                    }
                }
                return (char::from_u32(value).unwrap_or('\u{fffd}').to_string(), j);
            }
            (format!("\\{c}"), i + 2)
        }
    }
}

fn format_printf_arg(
    conversion: char,
    arg: &str,
    flags: &str,
    width: i64,
    precision: Option<usize>,
    err: &mut dyn Write,
    status: &mut i32,
) -> String {
    const MAX_PRINTF_FIELD: usize = 100_000;
    if width.unsigned_abs() > MAX_PRINTF_FIELD as u64
        || precision.is_some_and(|p| p > MAX_PRINTF_FIELD)
    {
        let _ = writeln!(
            err,
            "zlom: printf: szerokość/precyzja przekracza limit {MAX_PRINTF_FIELD}"
        );
        *status = 1;
        return String::new();
    }
    let left_align = flags.contains('-') || width < 0;
    let width = width.unsigned_abs() as usize;
    let zero_pad = flags.contains('0') && !left_align;

    let body: String = match conversion {
        's' => {
            let mut text = arg.to_string();
            if let Some(precision) = precision {
                text = text.chars().take(precision).collect();
            }
            text
        }
        'b' => {
            // Jak %s, ale sekwencje ucieczki w argumencie działają;
            // \c kończy wyjście (uproszczenie: ucina resztę argumentu).
            let chars: Vec<char> = arg.chars().collect();
            let mut text = String::new();
            let mut i = 0;
            while i < chars.len() {
                if chars[i] == '\\' && chars.get(i + 1) == Some(&'c') {
                    break;
                }
                if chars[i] == '\\' {
                    let (escaped, next) = printf_escape(&chars, i);
                    text.push_str(&escaped);
                    i = next;
                } else {
                    text.push(chars[i]);
                    i += 1;
                }
            }
            text
        }
        'q' => quote_bash_q(arg),
        'c' => arg
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default(),
        'd' | 'i' => {
            let number = parse_printf_int(arg, err, status);
            let mut text = number.unsigned_abs().to_string();
            if let Some(precision) = precision {
                if text.len() < precision {
                    text = format!("{}{text}", "0".repeat(precision - text.len()));
                }
            }
            let sign = if number < 0 {
                "-"
            } else if flags.contains('+') {
                "+"
            } else if flags.contains(' ') {
                " "
            } else {
                ""
            };
            format!("{sign}{text}")
        }
        'x' | 'X' | 'o' | 'u' => {
            let number = parse_printf_int(arg, err, status) as u64;
            let text = match conversion {
                'x' => format!("{number:x}"),
                'X' => format!("{number:X}"),
                'o' => format!("{number:o}"),
                _ => format!("{number}"),
            };
            let prefix = if flags.contains('#') {
                match conversion {
                    'x' if number != 0 => "0x",
                    'X' if number != 0 => "0X",
                    'o' => "0",
                    _ => "",
                }
            } else {
                ""
            };
            format!("{prefix}{text}")
        }
        'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
            let number: f64 = if arg.is_empty() {
                0.0
            } else {
                match arg.trim().replace(',', ".").parse() {
                    Ok(n) => n,
                    Err(_) => {
                        let _ = writeln!(err, "zlom: printf: {arg}: nieprawidłowa liczba");
                        *status = 1;
                        0.0
                    }
                }
            };
            let precision = precision.unwrap_or(6);
            let text = match conversion {
                'f' | 'F' => format!("{number:.precision$}"),
                'e' => format!("{number:.precision$e}"),
                'E' => format!("{number:.precision$E}"),
                _ => {
                    // %g: precyzja = cyfry znaczące, bez końcowych zer.
                    let text = format!("{number:.precision$e}");
                    text
                }
            };
            if flags.contains('+') && !text.starts_with('-') {
                format!("+{text}")
            } else {
                text
            }
        }
        other => {
            let _ = writeln!(err, "zlom: printf: %{other}: nieznana konwersja");
            *status = 1;
            format!("%{other}")
        }
    };

    // Wyrównanie do szerokości.
    let len = body.chars().count();
    if len >= width {
        return body;
    }
    let padding = width - len;
    if left_align {
        format!("{body}{}", " ".repeat(padding))
    } else if zero_pad
        && matches!(
            conversion,
            'd' | 'i' | 'x' | 'X' | 'o' | 'u' | 'f' | 'e' | 'g'
        )
    {
        // Zera po znaku/prefiksie.
        let (prefix, rest) = if let Some(rest) = body.strip_prefix('-') {
            ("-", rest)
        } else if let Some(rest) = body.strip_prefix('+') {
            ("+", rest)
        } else if let Some(rest) = body.strip_prefix("0x") {
            ("0x", rest)
        } else if let Some(rest) = body.strip_prefix("0X") {
            ("0X", rest)
        } else {
            ("", body.as_str())
        };
        format!("{prefix}{}{rest}", "0".repeat(padding))
    } else {
        format!("{}{body}", " ".repeat(padding))
    }
}

fn parse_printf_int(arg: &str, err: &mut dyn Write, status: &mut i32) -> i64 {
    let arg = arg.trim();
    if arg.is_empty() {
        return 0;
    }
    // 'a albo "a = kod znaku, jak w bashu.
    if (arg.starts_with('\'') || arg.starts_with('"')) && arg.len() > 1 {
        return arg.chars().nth(1).map(|c| c as i64).unwrap_or(0);
    }
    let parsed = if let Some(hex) = arg.strip_prefix("0x").or_else(|| arg.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16)
    } else if arg.len() > 1 && arg.starts_with('0') && arg[1..].chars().all(|c| c.is_ascii_digit())
    {
        i64::from_str_radix(arg, 8)
    } else {
        arg.parse::<i64>()
    };
    match parsed {
        Ok(number) => number,
        Err(_) => {
            let _ = writeln!(err, "zlom: printf: {arg}: nieprawidłowa liczba");
            *status = 1;
            0
        }
    }
}

// ---------------------------------------------------------------------------
// mapfile / readarray
// ---------------------------------------------------------------------------

/// `mapfile [-t] [-n liczba] [-s pomiń] [-O indeks] [-d delim] [-u fd]
/// [tablica]` — linie stdin do tablicy (domyślnie MAPFILE).
fn cmd_mapfile(shell: &mut Shell, args: &[String], err: &mut dyn Write) -> i32 {
    let mut strip_delimiter = false;
    let mut max_count: Option<usize> = None;
    let mut skip: usize = 0;
    let mut origin: usize = 0;
    let mut delimiter = b'\n';
    let mut fd: i32 = 0;
    let mut array_name = "MAPFILE".to_string();

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg.starts_with('-') && arg.len() > 1 {
            let flags: Vec<char> = arg[1..].chars().collect();
            let mut j = 0;
            let mut consumed_next = false;
            while j < flags.len() {
                match flags[j] {
                    't' => strip_delimiter = true,
                    'n' | 's' | 'O' | 'd' | 'u' => {
                        let rest: String = flags[j + 1..].iter().collect();
                        let value = if !rest.is_empty() {
                            rest
                        } else {
                            match args.get(i + 1) {
                                Some(value) => {
                                    consumed_next = true;
                                    value.clone()
                                }
                                None => {
                                    let _ = writeln!(
                                        err,
                                        "zlom: mapfile: -{} wymaga argumentu",
                                        flags[j]
                                    );
                                    return 2;
                                }
                            }
                        };
                        match flags[j] {
                            'n' => max_count = value.parse().ok(),
                            's' => skip = value.parse().unwrap_or(0),
                            'O' => origin = value.parse().unwrap_or(0),
                            'd' => delimiter = value.bytes().next().unwrap_or(0),
                            'u' => fd = value.parse().unwrap_or(0),
                            _ => unreachable!(),
                        }
                        break;
                    }
                    other => {
                        let _ = writeln!(err, "zlom: mapfile: -{other}: nieznana opcja");
                        return 2;
                    }
                }
                j += 1;
            }
            i += if consumed_next { 2 } else { 1 };
            continue;
        }
        array_name = arg.clone();
        i += 1;
    }
    if !crate::lexer::is_valid_name(&array_name) {
        let _ = writeln!(err, "zlom: mapfile: {array_name}: nieprawidłowa nazwa");
        return 2;
    }

    let mut lines: Vec<String> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut skipped = 0usize;
    let mut total_bytes = 0usize;
    loop {
        if let Some(max) = max_count {
            if max > 0 && lines.len() >= max {
                break;
            }
        }
        match crate::exec::read_fd_byte(fd) {
            None => {
                if !current.is_empty() && skipped >= skip {
                    lines.push(String::from_utf8_lossy(&current).to_string());
                }
                break;
            }
            Some(byte) if byte == delimiter => {
                if skipped < skip {
                    skipped += 1;
                } else {
                    let mut line = String::from_utf8_lossy(&current).to_string();
                    if !strip_delimiter {
                        line.push(delimiter as char);
                    }
                    lines.push(line);
                }
                current.clear();
            }
            Some(byte) => {
                current.push(byte);
                total_bytes += 1;
                if current.len() > 16 * 1024 * 1024 || total_bytes > 64 * 1024 * 1024 {
                    let _ = writeln!(err, "zlom: mapfile: wejście przekracza limit");
                    return 1;
                }
            }
        }
        if lines.len() > 1_000_000 {
            let _ = writeln!(err, "zlom: mapfile: za dużo linii (limit 1000000)");
            return 1;
        }
    }

    if origin == 0 {
        shell.set_array(&array_name, lines);
    } else {
        for (offset, line) in lines.into_iter().enumerate() {
            shell.set_array_elem(&array_name, origin + offset, &line);
        }
    }
    0
}
