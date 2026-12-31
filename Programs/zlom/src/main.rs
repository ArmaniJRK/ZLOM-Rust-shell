//! ZLOM — powłoka w stylu bash/sh, w całości napisana w Rust.
//! Zero zależności zewnętrznych; jedyny wyjątek to własny crate
//! `translations` z tego repozytorium (builtin `translate`).
//! Job control, edytor linii i termios przez własne FFI (sys.rs).
//!
//! Tryby: interaktywny REPL, `zlom -c "komenda"`, `zlom skrypt.zlom`,
//! powłoka logowania (`zlom -l`, `--login`, argv0 `-zlom` — tak
//! Termux uruchamia domyślną powłokę sesji).

mod android;
mod arith;
mod audit;
mod automation;
mod backup;
mod builtins;
mod config;
mod editor;
mod exec;
mod expand;
mod format;
mod guard;
mod history_file;
mod i18n;
mod lexer;
mod mould_core;
mod mouse;
mod mux;
mod os;
mod parser;
mod platform;
mod plugin_api;
mod plugins;
mod prompt;
mod regex;
mod sandbox;
mod secure_io;
mod shell;
mod suggest;
#[allow(dead_code)]
mod swapsrv_autostart;
mod sys;
mod theme;
mod tools;
mod translate_cmd;
mod tui;
mod wrapper;

use shell::Shell;
use std::io::IsTerminal;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Opcje powłoki w stylu bash/sh zbierane przed trybem pracy.
#[derive(Clone, Copy, Default)]
struct ShellOpts {
    unsafe_flag: bool,
    /// -l/--login albo argv0 z myślnikiem (-zlom): powłoka logowania.
    login: bool,
    /// -i/--interactive: wymuś tryb interaktywny (.zlomrc, pluginy).
    interactive: bool,
}

fn main() {
    // args_os + lossy: nie-UTF8 argv nie może panikować powłoki.
    let mut argv = std::env::args_os();
    let argv0 = argv
        .next()
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_default();
    let args: Vec<String> = argv.map(|arg| arg.to_string_lossy().into_owned()).collect();
    // Autostart SWAPSRV + index (porażka = ostrzeżenie, działamy dalej).
    swapsrv_autostart::ensure_for_args(&args, "zlom");
    let code = real_main(&args, argv0_is_login(&argv0));
    std::process::exit(code);
}

/// Konwencja Unix: powłoka logowania ma argv0 z wiodącym myślnikiem
/// (np. `-zlom`, czasem `-` + pełna ścieżka). Termux woła `-l`.
fn argv0_is_login(argv0: &str) -> bool {
    let base = argv0.rsplit('/').next().unwrap_or(argv0);
    (argv0.len() > 1 && argv0.starts_with('-')) || (base.len() > 1 && base.starts_with('-'))
}

fn real_main(args: &[String], argv0_login: bool) -> i32 {
    // Opcje w stylu bash/sh przed trybem: --unsafe, -l/--login,
    // -i/--interactive i ich kombinacje (-li, -il, -lic 'komenda').
    // Bez tego ZLOM jako domyślna powłoka Termuxa padał na `-l`
    // i każda sesja kończyła się od razu (code 2).
    let mut opts = ShellOpts {
        login: argv0_login,
        ..ShellOpts::default()
    };
    let mut args = args;
    loop {
        match args.first().map(|s| s.as_str()) {
            Some("--unsafe") => {
                opts.unsafe_flag = true;
                args = &args[1..];
            }
            Some("--login") => {
                opts.login = true;
                args = &args[1..];
            }
            Some("--interactive") => {
                opts.interactive = true;
                args = &args[1..];
            }
            Some(flag) if is_short_cluster(flag) => {
                // Klastr krótkich opcji: l, i, c. `c` bierze resztę
                // klastra albo następny argument jako komendę.
                let cluster = &flag[1..];
                let mut command: Option<String> = None;
                let mut rest_start = 1;
                for (idx, ch) in cluster.char_indices() {
                    match ch {
                        'l' => opts.login = true,
                        'i' => opts.interactive = true,
                        'h' => {
                            print_help();
                            return 0;
                        }
                        'V' => {
                            println!("zlom {VERSION}");
                            return 0;
                        }
                        'c' => {
                            let attached = &cluster[idx + ch.len_utf8()..];
                            if attached.is_empty() {
                                match args.get(1) {
                                    Some(cmd) => {
                                        command = Some(cmd.clone());
                                        rest_start = 2;
                                    }
                                    None => {
                                        eprintln!("{}", i18n::trf("requires_argument", &["-c"]));
                                        return 2;
                                    }
                                }
                            } else {
                                command = Some(attached.to_string());
                            }
                            break;
                        }
                        _ => {
                            eprintln!("{}", i18n::trf("unknown_option", &[flag]));
                            return 2;
                        }
                    }
                }
                match command {
                    Some(command) => {
                        return run_command(&command, &args[rest_start..], opts);
                    }
                    None => args = &args[1..],
                }
            }
            _ => break,
        }
    }
    let unsafe_flag = opts.unsafe_flag;
    match args.first().map(|s| s.as_str()) {
        None => repl(opts),
        Some("--help") | Some("-h") => {
            print_help();
            0
        }
        Some("--version") | Some("-V") => {
            println!("zlom {VERSION}");
            0
        }
        Some("--platform") => {
            match platform::Platform::detect() {
                Some(p) => println!("{p} ({})", p.rust_triple()),
                None => println!(
                    "niezadeklarowana ({}-{})",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ),
            }
            println!("możliwości: {}", os::capabilities_summary());
            let caps = os::capabilities();
            if !caps.mux {
                println!("{}", os::unsupported_message("mux"));
            }
            if !caps.tui {
                println!("{}", os::unsupported_message("tui"));
            }
            if !caps.sandbox_limits {
                println!("{}", os::unsupported_message("sandbox"));
            }
            if let Some(home) = os::home_dir() {
                println!("home: {}", home.display());
            }
            if let Some(dir) = os::zlom_dir() {
                println!("katalog zlom: {}", dir.display());
            }
            0
        }
        Some("plugin-native-helper") => plugin_api::run_native_helper_cli(&args[1..]),
        Some("mux") => mux::run_cli(&args[1..]),
        Some("doctor") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            tools::cmd_doctor(None, &args[1..], &mut out, &mut err)
        }
        Some("watch") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            tools::cmd_watch(&args[1..], &mut out, &mut err)
        }
        Some("session") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            tools::cmd_session(None, &args[1..], &mut out, &mut err)
        }
        Some("backup") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            backup::cmd_backup(None, &args[1..], &mut out, &mut err)
        }
        Some("cron") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            automation::cmd_cron(None, &args[1..], &mut out, &mut err)
        }
        Some("queue") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            automation::cmd_queue(None, &args[1..], &mut out, &mut err)
        }
        Some("notify") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            automation::cmd_notify(None, &args[1..], &mut out, &mut err)
        }
        Some("sysmon") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            tools::cmd_sysmon(&args[1..], &mut out, &mut err)
        }
        Some("wrapper") => {
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            wrapper::run_cli(&args[1..], &mut out, &mut err)
        }
        Some("mux-daemon") => match (args.get(1), args.get(2)) {
            (Some(name), Some(cwd)) => mux::run_daemon_opts(
                name,
                std::path::Path::new(cwd),
                args.iter().any(|a| a == "--restore"),
            ),
            _ => 2,
        },
        Some("--sandbox") => sandbox::run(&args[1..], unsafe_flag, None),
        Some(flag) if flag.starts_with("--sandbox=") => {
            match sandbox::SandboxMode::parse(&flag["--sandbox=".len()..]) {
                Some(mode) => sandbox::run(&args[1..], unsafe_flag, Some(mode)),
                None => {
                    eprintln!(
                        "zlom: nieznany tryb piaskownicy: {} (full|limits|off)",
                        &flag["--sandbox=".len()..]
                    );
                    2
                }
            }
        }
        Some("--") => match args.get(1) {
            Some(path) => run_script_file(path, &args[2..], opts),
            None => repl(opts),
        },
        // Sam myślnik: komendy ze stdin, jak bash/sh.
        Some("-") => repl(opts),
        Some(flag) if flag.starts_with('-') && flag.len() > 1 => {
            eprintln!("{}", i18n::trf("unknown_option", &[flag]));
            2
        }
        Some(path) => run_script_file(path, &args[1..], opts),
    }
}

/// Czy argument to klastr krótkich opcji (-l, -li, -lic, -h...).
/// Długie opcje (--login) i sam myślnik obsługiwane są osobno.
fn is_short_cluster(flag: &str) -> bool {
    flag.len() > 1
        && flag.starts_with('-')
        && !flag.starts_with("--")
        && flag[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
}

/// `zlom [-l] [-i] -c 'komenda' [nazwa [$1...]]` — jak bash:
/// login wczytuje ~/.zlom_profile, interactive ~/.zlomrc.
fn run_command(command: &str, name_args: &[String], opts: ShellOpts) -> i32 {
    let mut shell = Shell::new(opts.interactive);
    shell.unsafe_mode |= opts.unsafe_flag;
    if let Some(name) = name_args.first() {
        shell.arg0 = name.clone();
        shell.positional = name_args[1..].to_vec();
    }
    load_startup_files(&mut shell, opts);
    audit::maybe_log(shell.get_var("ZLOM_AUDIT"), shell.get_var("HOME"), command);
    exec::run_line_expanded(&mut shell, command);
    exec::run_exit_trap(&mut shell);
    shell.should_exit.unwrap_or(shell.last_status)
}

/// Pliki startowe powłoki logowania/interaktywnej: najpierw profil
/// ~/.zlom_profile (tylko login), potem ~/.zlomrc i wtyczki
/// (interaktywna albo login). Te same zasady zaufania co .zlomrc:
/// tylko własny plik bez zapisu dla grupy/innych.
fn load_startup_files(shell: &mut Shell, opts: ShellOpts) {
    if !opts.login && !opts.interactive {
        return;
    }
    let Some(home) = shell.get_var("HOME").map(|s| s.to_string()) else {
        return;
    };
    if opts.login {
        load_trusted_rc(shell, &format!("{home}/.zlom_profile"));
    }
    load_trusted_rc(shell, &format!("{home}/.zlomrc"));
    // Wtyczki ~/.zlom/plugins/*.zlom po .zlomrc (plugins.rs);
    // błąd wtyczki nie kończy powłoki.
    plugins::load_plugins(shell, &home);
}

fn load_trusted_rc(shell: &mut Shell, rc: &str) {
    if !std::path::Path::new(rc).exists() {
        return;
    }
    match plugins::read_trusted_file(std::path::Path::new(rc)) {
        Some(content) => {
            exec::run_script(shell, &content);
        }
        None => eprintln!(
            "zlom: UWAGA: pomijam {rc}: właściciel inny niż Ty, \
             zapis dla grupy/innych albo niezaufany katalog HOME \
             (chmod 600 {rc}; HOME bez zapisu dla grupy/innych)"
        ),
    }
}

fn run_script_file(path: &str, script_args: &[String], opts: ShellOpts) -> i32 {
    // Tryb piaskownicy z config.rdza / ZLOM_SANDBOX_MODE (full|limits)
    // obejmuje też zwykłe `zlom skrypt`; off/brak = normalne wykonanie.
    // Pliki obcego języka też idą przez piaskownicę (dziecko zlom
    // auto-tłumaczy je już w środku).
    if let Some(code) = sandbox::maybe_run_script(path, script_args, opts.unsafe_flag) {
        return code;
    }
    let mut shell = Shell::new(opts.interactive);
    shell.unsafe_mode |= opts.unsafe_flag;
    load_startup_files(&mut shell, opts);
    shell.arg0 = path.to_string();
    shell.positional = script_args.to_vec();
    // zlom skrypt.py: konflikt języka — auto-tłumaczenie X2rust --run.
    if translate_cmd::foreign_language(path).is_some() && std::path::Path::new(path).is_file() {
        let mut err = std::io::stderr();
        if let Some(status) = translate_cmd::try_auto_run(&mut shell, path, script_args, &mut err) {
            return status;
        }
    }
    match secure_io::read_capped_string(std::path::Path::new(path), secure_io::MAX_SCRIPT_BYTES) {
        Ok(content) => {
            let mut entry = path.to_string();
            for arg in script_args {
                entry.push(' ');
                entry.push_str(arg);
            }
            audit::maybe_log(shell.get_var("ZLOM_AUDIT"), shell.get_var("HOME"), &entry);
            exec::run_script(&mut shell, &content);
            exec::run_exit_trap(&mut shell);
            shell.should_exit.unwrap_or(shell.last_status)
        }
        Err(e) => {
            eprintln!("zlom: {path}: {e}");
            127
        }
    }
}

fn print_help() {
    println!("zlom {VERSION} — powłoka w stylu bash/sh, w całości w Rust");
    println!();
    println!("Użycie:");
    println!("  zlom                  tryb interaktywny (REPL)");
    println!("  zlom -l | --login     powłoka logowania (tak Termux woła domyślną");
    println!("                        powłokę sesji; wczytuje ~/.zlom_profile,");
    println!("                        potem ~/.zlomrc i wtyczki; argv0 -zlom też)");
    println!("  zlom -i | --interactive");
    println!("                        wymuś tryb interaktywny (.zlomrc, wtyczki)");
    println!("  zlom -lic \"komenda\"   kombinacje -l/-i/-c jak bash/sh");
    println!("  zlom -c \"komenda\" [nazwa [argumenty]]");
    println!("                        wykonaj jedną komendę ($0=nazwa, $1... argumenty)");
    println!("  zlom skrypt.zlom [argumenty]");
    println!("  zlom skrypt.py [argumenty]   plik obcego języka: auto-tłumaczenie");
    println!("                        X2rust --run (wyłącz: ZLOM_NO_AUTOTRANSLATE=1)");
    println!("                        wykonaj skrypt ($0=skrypt, $1... argumenty)");
    println!("  zlom --sandbox[=full|limits|off] [--timeout N] [--clean-env] skrypt [argumenty]");
    println!("                        piaskownica: limity zasobów (CPU, 512 MiB RAM,");
    println!("                        pliki/procesy) i timeout (domyślnie 30 s,");
    println!("                        --timeout 0 = bez timeoutu ściennego);");
    println!("                        --clean-env = środowisko tylko PATH/HOME/TERM/LANG.");
    println!("                        full = namespaces+chroot+seccomp albo jasny błąd");
    println!("                        (nigdy ciche obniżenie do limits); limits = limity");
    println!("                        zasobów/timeout; off = jawny brak piaskownicy.");
    println!("                        Domyślny tryb: config sandbox.mode / ZLOM_SANDBOX_MODE");
    println!("                        UWAGA: limits to nie izolacja namespace — skrypt działa");
    println!("                        jako Ty, w bieżącym katalogu, z dostępem do plików");
    println!("                        i sieci; limity chronią przed zawieszeniem/zalaniem,");
    println!("                        nie przed złośliwym kodem (użyj konta/kontenera/VM)");
    println!("  zlom --unsafe         wyłącz strażnika destrukcyjnych komend");
    println!("  zlom --help           ta pomoc");
    println!("  zlom --version        wersja");
    println!();
    println!("W trybie interaktywnym wczytuje ~/.zlomrc (tylko własny,");
    println!("bez zapisu dla grupy/innych), potem wtyczki ~/.zlom/plugins/*.zlom");
    println!("(alfabetycznie, te same zasady zaufania; ZLOM_NO_PLUGINS=1 wyłącza),");
    println!("historia wspólna dla paneli mux w ~/.zlom_history (0600,");
    println!("blokada flock, dedup kolejnych, limit ZLOM_HISTSIZE).");
    println!("Pluginy API 2.0: plugin list|search [zapytanie]|install <katalog|nazwa[@wersja]>");
    println!("                 plugin publish|fetch (rejestr SWAPSRV), enable|disable|info|run");
    println!("Narzędzia: zlom doctor [--json] [--fix] | watch <ścieżka> --exec KOMENDA");
    println!("           zlom session list|save|restore|mux <nazwa> | sysmon [--json] [--top]");
    println!("           zlom backup create [nazwa] [--keep N] | list | restore <nazwa> [--force]");
    println!("Moduły:    zlom wrapper list|run|status|stop|restart <moduł> | discover");
    println!("                        autonomiczne programy (zlom-edit/-proc/-db/-dev/-ai/-usb)");
    println!("                        rejestracja/heartbeat/IPC przez SWAPSRV, fallback lokalny");
    println!("Automatyzacja: cron add --every 5m|--schedule \"0 9 * * mon-fri\" [--script PLIK] -- KOMENDA");
    println!(
        "           cron list|show|run|enable|disable|remove <id|nazwa> | run-due [--dry-run]"
    );
    println!("           cron daemon [--interval S] [--detach|--stop] | status  (~/.zlom/cron.rdza 0600)");
    println!("           queue add [--priority N] [--retries N] [--script PLIK] -- KOMENDA");
    println!("           queue list|show|cancel|retry|remove <id|nazwa> | run [--once|--max N]");
    println!("           queue worker [--interval S] [--detach|--stop] | clear | status (~/.zlom/queue.rdza)");
    println!("           notify on|off|status|send|test|log | notify run -- KOMENDA");
    println!(
        "                        powiadomienia o błędach zadań (opt-in; dzwonek, notify-send,"
    );
    println!("                        ~/.zlom/notifications.log); watch --notify-on-error też powiadamia.");
    println!("                        snapshoty sesji/configu/pluginów (~/.zlom/backups, SHA-256)");
    println!("(manifest plugin.rdza, Python/Rust/native, uprawnienia i sandbox).");
    println!("  zlom mux new <nazwa> [katalog] [-d] | mux attach <nazwa> | mux list | mux windows <nazwa> | mux kill <nazwa>");
    println!("                        multiplekser: sesje/okna/panele, kolory SGR, scrollback");
    println!("                        Ctrl-B %/\" podział, c/n/p/0-9 okna, [ scrollback, d detach");
    println!("Edytor: inteligentne podpowiedzi (historia, subkomendy i flagi");
    println!("z tabel i stron man/*.1, literówki; strzałka w prawo/End");
    println!("przyjmuje, Tab dopełnia,");
    println!("ZLOM_NO_SUGGEST=1 wyłącza), podświetlanie składni (ZLOM_NO_COLOR");
    println!("albo NO_COLOR wyłącza), Ctrl-R = szukanie w historii wstecz.");
    println!("Mysz i dotyk (SGR 1006, Termux: stuknięcie/przeciągnięcie):");
    println!("klik stawia kursor, przeciągnięcie zaznacza i kopiuje (OSC 52),");
    println!("2x klik słowo, kółko/swipe historia, TUI klikalne zakładki,");
    println!("mux: klik fokus, przeciąganie granicy = rozmiar panelu,");
    println!("klik okna na pasku statusu, 2x klik panel = zoom.");
    println!("Wyłączenie: ZLOM_MOUSE=0 (zaznaczanie terminala wraca).");
    println!("Prompt: ZLOM_THEME=plain|color|minimal|atom, prawy prompt z godziną");
    println!("i gałęzią gita (ZLOM_NO_RPROMPT=1 wyłącza).");
    println!("Audyt: ZLOM_AUDIT=1 dopisuje komendy ze znacznikiem czasu do");
    println!("~/.zlom_audit.log (0600), ZLOM_AUDIT=/ścieżka do wskazanego pliku.");
    println!("Strażnik: ZLOM_STRICT=1 odmawia groźnych komend w skryptach,");
    println!("ZLOM_UNSAFE=1 wyłącza go całkowicie.");
    println!("Konfiguracja: ~/.zlom/config.rdza (format .rdza z RDZA);");
    println!("w powłoce: `config` pokazuje, `config init` tworzy przykład,");
    println!("`config edit` otwiera w $EDITOR. Język komunikatów: ZLOM_LANG=pl|en");
    println!("(albo LANG; domyślnie polski). `tui` otwiera pełnoekranowy");
    println!("przeglądacz historii/plików/zadań.");
    println!("W powłoce wpisz `help`, żeby zobaczyć komendy wbudowane.");
}

fn repl(opts: ShellOpts) -> i32 {
    // TTY decyduje o edytorze linii i job control; -i/--login
    // wymuszają semantykę interaktywną (.zlomrc, pluginy, profil)
    // także przy stdin z potoku, jak bash -i / bash -l.
    let tty = std::io::stdin().is_terminal();
    let interactive = tty || opts.interactive;
    let mut shell = Shell::new(interactive);
    shell.unsafe_mode |= opts.unsafe_flag;

    // Konfiguracja ~/.zlom/config.rdza (format .rdza z RDZA):
    // motyw, prompt (PS1), historia, aliasy, env, wtyczki.
    // Zmienne środowiska mają pierwszeństwo przed plikiem.
    if let Some(home) = shell.get_var("HOME").map(|s| s.to_string()) {
        let cfg = config::load(&home);
        for warning in &cfg.warnings {
            eprintln!("{warning}");
        }
        config::apply(&mut shell, &cfg);
    }

    if tty && os::capabilities().job_control {
        // Job control (tylko unix): powłoka ignoruje sygnały
        // terminala, dzieci dostają domyślne dyspozycje i własne
        // grupy procesów. Na Windowsie REPL działa bez job
        // control (jobs/bg/fg zgłaszają jasny błąd), edytor
        // degraduje się do czytania linii z promptem.
        sys::ignore_job_signals();
        if sys::getpgrp() != sys::getpid() {
            sys::setpgid(0, 0);
        }
        shell.shell_pgid = sys::getpgrp();
        if sys::tcgetpgrp(0) != shell.shell_pgid {
            sys::tcsetpgrp(0, shell.shell_pgid);
        }
        shell.job_control = true;
    }
    if interactive || opts.login {
        // Bezpieczeństwo PATH: pusty wpis albo `.` = bieżący katalog.
        if let Some(path) = shell.get_var("PATH") {
            if guard::path_has_unsafe_entry(path) {
                eprintln!(
                    "zlom: UWAGA: PATH zawiera pusty wpis albo '.' (bieżący katalog) — \
                     wyszukiwanie komend go pomija, ale inne programy mogą nie"
                );
            }
        }
        // Profil logowania (login), potem .zlomrc i wtyczki.
        load_startup_files(
            &mut shell,
            ShellOpts {
                interactive,
                ..opts
            },
        );
    }

    // Trwała, wspólna historia: ~/.zlom_history (0600, limit
    // ZLOM_HISTSIZE) współdzielona przez panele/sesje mux i osobne
    // powłoki. Dopisywanie pod flockiem z dedupem kolejnych,
    // synchronizacja przed promptem dokłada wpisy z innych paneli
    // bez restartu (history_file::SharedHistory).
    let history_cap = history_file::histsize(shell.get_var("ZLOM_HISTSIZE"));
    let history_path = shell.get_var("HOME").map(history_file::history_path);
    let (mut shared_history, initial_history) =
        history_file::SharedHistory::new(history_path, history_cap);
    shell.history = initial_history;

    // REPL zbiera kontynuacje wielolinijkowe: dopóki wejście jest
    // niekompletne (parser::is_complete), dokłada linie z promptem PS2.
    // Na terminalu działa własny edytor linii (raw mode, Tab, historia);
    // na potoku czytamy bajt po bajcie, żeby builtin `read` mógł
    // dzielić stdin z REPL bez buforowania kradnącego dane.
    let mut buffer = String::new();
    loop {
        if buffer.is_empty() {
            // Wpisy z innych paneli mux/sesji pojawiają się w
            // historii (góra/dół, Ctrl-R, duch, !!) bez restartu.
            shared_history.sync(&mut shell.history);
        }
        if let Some(code) = shell.should_exit {
            exec::run_exit_trap(&mut shell);
            return shell.should_exit.unwrap_or(code);
        }
        let prompt_text = if buffer.is_empty() {
            if interactive {
                for note in shell.reap_jobs() {
                    println!("{note}");
                }
            }
            prompt::left_prompt(&shell)
        } else {
            "> ".to_string()
        };
        let rprompt_text = if tty && buffer.is_empty() {
            prompt::right_prompt(&shell)
        } else {
            None
        };
        let line = if tty {
            match editor::read_line_raw_rprompt(&prompt_text, rprompt_text.as_deref(), &shell) {
                editor::ReadResult::Line(line) => Some(line),
                editor::ReadResult::Cancelled => {
                    // Ctrl-C anuluje linię (i kontynuację), nie powłokę.
                    buffer.clear();
                    shell.last_status = 130;
                    continue;
                }
                editor::ReadResult::Eof => None,
            }
        } else {
            exec::read_stdin_line()
        };
        match line {
            None => {
                if tty {
                    println!();
                }
                if !buffer.trim().is_empty() {
                    // Urwane wejście na EOF: wykonaj, parser zgłosi błąd.
                    let line = std::mem::take(&mut buffer);
                    shared_history.record(&mut shell.history, &line.clone());
                    audit::maybe_log(shell.get_var("ZLOM_AUDIT"), shell.get_var("HOME"), &line);
                    exec::run_line_expanded(&mut shell, &line);
                }
                exec::run_exit_trap(&mut shell);
                return shell.should_exit.unwrap_or(shell.last_status);
            }
            Some(line) => {
                if buffer.is_empty() && line.trim().is_empty() {
                    continue;
                }
                if buffer.len().saturating_add(line.len()) > secure_io::MAX_SCRIPT_BYTES as usize {
                    eprintln!(
                        "zlom: wejście przekracza limit {} bajtów — odrzucam kontynuację",
                        secure_io::MAX_SCRIPT_BYTES
                    );
                    buffer.clear();
                    shell.last_status = 2;
                    continue;
                }
                if !buffer.is_empty() {
                    buffer.push('\n');
                }
                buffer.push_str(&line);
                if !parser::is_complete(&buffer) {
                    continue;
                }
                let input = std::mem::take(&mut buffer);
                // Ekspansja historii tylko dla jednolinijkowych wpisów.
                let expanded = if input.contains('\n') {
                    input
                } else {
                    expand_history(&shell, &input)
                };
                shared_history.record(&mut shell.history, &expanded.clone());
                audit::maybe_log(
                    shell.get_var("ZLOM_AUDIT"),
                    shell.get_var("HOME"),
                    &expanded,
                );
                exec::run_line_expanded(&mut shell, &expanded);
            }
        }
    }
}

/// Ekspansja historii: `!!` = poprzednia komenda, `!n` = komenda numer n.
fn expand_history(shell: &Shell, line: &str) -> String {
    const MAX_EXPANDED_HISTORY: usize = 1024 * 1024;
    // Jak bash: brak ekspansji w pojedynczych cudzysłowach i po \!.
    // Wklejony tekst z '!!' nie może wykonać poprzedniej komendy.
    let mut out = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut in_single = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && !in_single && i + 1 < chars.len() && chars[i + 1] == '!' {
            out.push('!');
            i += 2;
            continue;
        }
        if c == '\'' {
            in_single = !in_single;
            out.push(c);
            i += 1;
            continue;
        }
        if !in_single && c == '!' && i + 1 < chars.len() {
            if chars[i + 1] == '!' {
                if let Some(prev) = shell.history.last() {
                    if out.len().saturating_add(prev.len()) > MAX_EXPANDED_HISTORY {
                        out.push_str("!!");
                    } else {
                        out.push_str(prev);
                    }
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
                            if out.len().saturating_add(entry.len()) > MAX_EXPANDED_HISTORY {
                                out.push('!');
                                out.push_str(&num);
                            } else {
                                out.push_str(entry);
                            }
                            i = j;
                            continue;
                        }
                    }
                }
            }
        }
        out.push(c);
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
        assert_eq!(expand_history(&shell, "echo '!!'"), "echo '!!'");
        assert_eq!(expand_history(&shell, "echo \\!!"), "echo !!");
    }

    #[test]
    fn login_argv0_and_clusters() {
        assert!(argv0_is_login("-zlom"));
        assert!(argv0_is_login("-/data/data/com.termux/files/usr/bin/zlom"));
        assert!(!argv0_is_login("zlom"));
        assert!(!argv0_is_login("/usr/bin/zlom"));
        assert!(!argv0_is_login("-"));
        assert!(is_short_cluster("-l"));
        assert!(is_short_cluster("-lic"));
        assert!(!is_short_cluster("--login"));
        assert!(!is_short_cluster("-"));
        assert!(!is_short_cluster("skrypt.zlom"));
    }

    #[test]
    fn history_expansion_is_capped() {
        let mut shell = Shell::new(false);
        shell.history.push("x".repeat(600_000));
        let expanded = expand_history(&shell, "!! !! !!");
        assert!(expanded.len() <= 1024 * 1024 + 8, "{}", expanded.len());
        assert!(expanded.contains("!!"));
    }
}
