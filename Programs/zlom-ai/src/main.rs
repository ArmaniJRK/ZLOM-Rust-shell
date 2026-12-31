//! zlom-ai — offline'owy lokalny asystent ZLOM (rdzeń Rust + rdzeń MOULD).
//!
//! Domyślnie zero sieci: odpowiedzi z lokalnej bazy wiedzy/reguł.
//! Ollama tylko po jawnej konfiguracji i tylko na loopback.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use zlom_ai::config::{validate_ollama_url, Config, Lang};
use zlom_ai::knowledge::{self, Answer, Source};
use zlom_ai::{
    audit, auditd, clamav, doctor, explain_command, fixer, history, learning, meth, mould_core,
    ollama, opendkim, suggest, swapsrv_autostart, tester, wazuh,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "zlom-ai {VERSION} — offline'owy lokalny asystent ZLOM (rdzeń Rust + rdzeń MOULD)

Użycie: zlom-ai [opcje] <komenda> [argumenty]

KOMENDY:
  ask <pytanie...>             odpowiedź z lokalnej bazy wiedzy/reguł
                               (alias: zapytaj)
  chat                         rozmowa w terminalu (alias: czat);
                               /exit, /help, /history w środku
  doctor [--probe]             diagnostyka lokalna: sieć, ollama,
                               model, wiedza, historia, rdzeń MOULD
                               (alias: diagnoza; --probe pyta ollamę
                               na localhost o /api/tags)
  explain command <komenda...> rozbij komendę powłoki i ostrzeż
                               o groźnych wzorcach (alias: wyjasnij)
  suggest [kontekst...]        podpowiedzi następnych komend
                               (alias: podpowiedz)
  history [ile]                ostatnie wpisy historii lokalnej
  history clear                kasuje historię (alias: historia)
  knowledge                    lista tematów lokalnej bazy wiedzy
  privacy                      zasady prywatności wprost
  mould check|info|emit|run <plik.mould>
                               rdzeń MOULD (jak w SWAPSRV)
  test modules                 moduły testowe ekosystemu (alias: testuj)
  test run <modul> [--root R]  testy offline modułu (cargo/cola --offline)
  test all [--root R] [--fail-fast]
                               testy offline wszystkich modułów
  test [sciezka]               testy offline projektu (Cargo.toml/
                               Cargo.rdza/Cola.rdza), raport w ~/.zlom-ai/tests/
  test apps | test app <nazwa> [--apply]
                               aplikacje testowe w kopii roboczej
                               (buggy-rust, mould-ok, cx80-mix,
                               clamav-smoke, audit-smoke, wazuh-smoke,
                               translations-smoke); oryginał nietknięty
  test clamav [sciezka] [--quarantine KATALOG]
                               skan ClamAV offline (alias: clamav,
                               antywirus); domyślnie tylko raport,
                               SKIP bez clamscan; kody OK=0
                               INFECTED=1 ERROR=2 SKIP=3
  test auditd [--since today]  Linux Audit tylko-do-odczytu:
                               status/reguły/zdarzenia (alias:
                               auditd); SKIP bez narzędzi/roota
  audit [all|security|modules] [--json] [--notify]
                               aplikacja audytująca: łączny audyt
                               12 programów + ClamAV/auditd/Wazuh/
                               OpenDKIM/meth, trend, historia w
                               ~/.zlom-ai/audits/ (alias: audyt;
                               SKIP = brak narzędzia, nie porażka;
                               kody OK=0 WARN=1 FAIL=2 CRITICAL=3)
  audit report | audit history ostatni audyt / historia audytów
  audit schedule --every 6h|12h|daily|weekly
                 [--modules all|security|lista] [--notify] [--apply]
                               harmonogram okresowego testowania;
                               domyślnie WYŁĄCZONY, dry-run bez
                               --apply; --apply: ZLOM cron, inaczej
                               systemd user timer, inaczej daemon
  audit schedule status|off    status / wyłączenie harmonogramu
  audit daemon [--interval SEK] [--once] [--notify]
                               pętla audytu w tle (lock jednej
                               instancji, pominięte biegi raportowane)
  test auditd rules [--apply]  proponowane reguły audytu ZLOM
                               (dry-run; --apply z backupem)
  test wazuh [--alerts PLIK]   Wazuh lokalnie offline: status,
                               config, alerty (alias: wazuh);
                               bez API/sieci, SKIP bez instalacji
  test wazuh rules [--apply]   proponowane reguły Wazuh dla ZLOM
                               (XML dry-run; --apply z backupem,
                               restart nigdy automatycznie)
  test opendkim [--config PLIK] [--message PLIK.eml] [--dns]
                               OpenDKIM offline: config, prawa
                               kluczy (metadane), nagłówek
                               DKIM-Signature; --dns jawnie pozwala
                               sprawdzić rekord DNS (sieć!)
  test opendkim config [--apply]
                               proponowana konfiguracja dry-run;
                               --apply z backupem, kluczy nie
                               generuje, usług nie restartuje
  test meth [sciezka]          meth: metadata binarek ELF/PE/APK
                               offline, entropia/sekcje/hardening
                               (alias: meth; bez ścieżki binarki
                               ekosystemu; heurystyki, bez
                               sygnatur payloadów)
  test fix [sciezka|app NAZWA] [--apply] [--rounds N]
                               pętla test->poprawka->retest
                               (domyślnie dry-run, maks. 3 rundy)
  test report                  ostatni raport testów
  fix [sciezka] [--apply] [--only fmt,clippy,compiler]
                               poprawki kodu regułami offline;
                               domyślnie dry-run z diffem, zapis
                               tylko z --apply i backupem (alias: popraw)
  learn stats                  samonauka: wagi reguł i liczniki
  learn index [katalog]        indeks BM25 z repo (offline, przyrostowy)
  learn teach \"fraza => odpowiedź\"
                               naucz własnego wpisu (alias: naucz)
  learn forget <fraza|--all>   zapomnij wpis/wszystko (alias: zapomnij)
  learn unknown                pytania bez odpowiedzi
  learn good|bad               oceń ostatnią odpowiedź/poprawkę
  learn export|import PLIK.rdza
                               eksport/import samonauki

OPCJE (przed komendą):
  --lang pl|en                 język odpowiedzi (domyślnie: wykrywany)
  --json                       wyjście JSON
  --no-history                 nie zapisuj historii
  --history-file PLIK          plik historii (domyślnie
                               ~/.zlom-ai/history.rdza, prawa 0600)
  --knowledge-file PLIK        własne wpisy wiedzy: linie
                               \"fraza => odpowiedź\" (lokalny plik)
  --model-file PLIK            opcjonalny lokalny plik modelu
                               (walidowany przez doctor; inferencję
                               robi lokalna ollama, nie zlom-ai)
  --ollama URL                 opcjonalna ollama, TYLKO loopback:
                               http://127.0.0.1:11434 / localhost / [::1]
  --ollama-model NAZWA         nazwa modelu w ollamie
  -h, --help                   ta pomoc
  --version                    wersja

ZMIENNE: ZLOM_AI_LANG, ZLOM_AI_HISTORY, ZLOM_AI_HOME,
ZLOM_AI_NO_HISTORY=1, ZLOM_AI_KNOWLEDGE_FILE, ZLOM_AI_MODEL_FILE,
ZLOM_AI_OLLAMA, ZLOM_AI_OLLAMA_MODEL, ZLOM_AI_TEST_APPS,
ZLOM_AI_TEST_TIMEOUT_SECS, ZLOM_AI_CLAMSCAN, ZLOM_AI_CLAMAV_DB,
ZLOM_AI_AUDITCTL, ZLOM_AI_AUSEARCH, ZLOM_AI_AUREPORT,
ZLOM_AI_WAZUH_HOME, ZLOM_AI_WAZUH_CONTROL, ZLOM_AI_OPENDKIM,
ZLOM_AI_OPENDKIM_TESTKEY, ZLOM_AI_SYSTEMCTL, SWAPSRV_AUTOSTART
(0 wyłącza autostart SWAPSRV przy starcie), SWAPSRV_BIN,
SWAPSRV_HOME, SWAPSRV_URL.

SAMONAUKA: uczenie na lokalnych doświadczeniach i indeksie
wiedzy (wagi reguł, BM25), nie trening modelu językowego.
Testy i poprawki działają offline; zapis kodu tylko z --apply.

PRYWATNOŚĆ: domyślnie zero sieci i zero telemetrii. Historia tylko
lokalnie (0600, katalog 0700, ostatnie 1000 wpisów). Jedyny możliwy
ruch sieciowy to skonfigurowana przez Ciebie ollama na loopback;
inne adresy są odrzucane przed połączeniem."
    )
}

struct Parsed {
    config: Config,
    args: Vec<String>,
}

fn parse_args(argv: &[String]) -> Result<Parsed, String> {
    let mut config = Config::from_env();
    let mut args: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        // Opcje globalne tylko przed komendą; po komendzie wszystko
        // jest jej argumentem (np. explain command ls --help).
        if !args.is_empty() {
            args.push(a.clone());
            i += 1;
            continue;
        }
        let mut take_value = |name: &str| -> Result<String, String> {
            i += 1;
            argv.get(i)
                .cloned()
                .ok_or_else(|| format!("{name} wymaga wartości"))
        };
        match a.as_str() {
            "--json" => config.json = true,
            "--no-history" => config.no_history = true,
            "--lang" => config.lang = Some(Lang::parse(&take_value("--lang")?)?),
            "--history-file" => config.history_path = PathBuf::from(take_value("--history-file")?),
            "--knowledge-file" => {
                config.knowledge_file = Some(PathBuf::from(take_value("--knowledge-file")?))
            }
            "--model-file" => config.model_file = Some(PathBuf::from(take_value("--model-file")?)),
            "--ollama" => config.ollama_url = Some(take_value("--ollama")?),
            "--ollama-model" => config.ollama_model = Some(take_value("--ollama-model")?),
            _ if a.starts_with("--lang=") => {
                config.lang = Some(Lang::parse(&a["--lang=".len()..])?)
            }
            _ if a.starts_with("--history-file=") => {
                config.history_path = PathBuf::from(&a["--history-file=".len()..])
            }
            _ if a.starts_with("--knowledge-file=") => {
                config.knowledge_file = Some(PathBuf::from(&a["--knowledge-file=".len()..]))
            }
            _ if a.starts_with("--model-file=") => {
                config.model_file = Some(PathBuf::from(&a["--model-file=".len()..]))
            }
            _ if a.starts_with("--ollama-model=") => {
                config.ollama_model = Some(a["--ollama-model=".len()..].to_string())
            }
            _ if a.starts_with("--ollama=") => {
                config.ollama_url = Some(a["--ollama=".len()..].to_string())
            }
            _ => args.push(a.clone()),
        }
        i += 1;
    }
    Ok(Parsed { config, args })
}

fn record(config: &Config, kind: &str, text: &str) {
    if config.no_history {
        return;
    }
    if let Err(e) = history::append(&config.history_path, kind, text) {
        eprintln!("zlom-ai: historia: {e}");
    }
}

fn load_extra(config: &Config) -> Result<Vec<knowledge::ExtraEntry>, String> {
    match &config.knowledge_file {
        Some(path) => knowledge::load_knowledge_file(path),
        None => Ok(Vec::new()),
    }
}

/// Odpowiada na pytanie: skonfigurowana ollama na loopback, inaczej
/// lokalne reguły. Niedozwolony adres ollamy = twardy błąd (bez
/// połączenia i bez cichego fallbacku); niedostępna ollama = jawne
/// ostrzeżenie na stderr i odpowiedź lokalna.
fn answer_question(config: &Config, question: &str) -> Result<Answer, String> {
    let lang = config.lang_for(question);
    if let Some(url) = &config.ollama_url {
        let endpoint = validate_ollama_url(url)?;
        match &config.ollama_model {
            Some(model) => {
                let prompt = match lang {
                    Lang::Pl => format!(
                        "Jesteś lokalnym asystentem ekosystemu ZLOM. Odpowiadaj po polsku, krótko i konkretnie.\nPytanie: {question}"
                    ),
                    Lang::En => format!(
                        "You are the local ZLOM ecosystem assistant. Answer in English, briefly and concretely.\nQuestion: {question}"
                    ),
                };
                match ollama::generate(&endpoint, model, &prompt, Duration::from_secs(60)) {
                    Ok(text) => {
                        return Ok(Answer {
                            text,
                            topic: Some(model.clone()),
                            score: 0,
                            source: Source::Ollama,
                        })
                    }
                    Err(e) => {
                        eprintln!("zlom-ai: {e}; odpowiadam z lokalnych reguł (offline)");
                    }
                }
            }
            None => {
                eprintln!(
                    "zlom-ai: ollama skonfigurowana bez --ollama-model; odpowiadam z lokalnych reguł"
                );
            }
        }
    }
    let extra = load_extra(config)?;
    Ok(learning::ask_with_learning(config, question, lang, &extra))
}

fn print_answer(config: &Config, answer: &Answer) {
    if config.json {
        println!(
            "{{\"ok\":true,\"source\":\"{}\",\"topic\":{},\"answer\":\"{}\"}}",
            answer.source.code(),
            answer
                .topic
                .as_ref()
                .map(|t| format!("\"{}\"", ollama::json_escape(t)))
                .unwrap_or_else(|| "null".into()),
            ollama::json_escape(&answer.text)
        );
    } else {
        println!("{}", answer.text);
    }
}

fn cmd_chat(config: &Config) -> Result<(), String> {
    let interactive = std::io::stdin().is_terminal();
    let lang = config.lang.unwrap_or(Lang::Pl);
    if interactive {
        println!(
            "{}",
            match lang {
                Lang::Pl => "zlom-ai chat — offline, lokalne reguły. /help, /exit.",
                Lang::En => "zlom-ai chat — offline, local rules. /help, /exit.",
            }
        );
    }
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        if interactive {
            print!("zlom-ai> ");
            let _ = std::io::stdout().flush();
        }
        let Some(line) = lines.next() else { break };
        let line = line.map_err(|e| e.to_string())?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match line {
            "/exit" | "/quit" | "exit" | "quit" => break,
            "/help" => {
                println!(
                    "{}",
                    match lang {
                        Lang::Pl => "Pytaj wprost (np. czym jest RDZA?), /history pokazuje historię, /exit kończy. explain/suggest/doctor działają jako osobne komendy zlom-ai.",
                        Lang::En => "Ask directly (e.g. what is RDZA?), /history shows history, /exit ends. explain/suggest/doctor are separate zlom-ai commands.",
                    }
                );
                continue;
            }
            "/history" => {
                print_history(config, 10)?;
                continue;
            }
            _ => {}
        }
        let answer = answer_question(config, line)?;
        record(config, "chat", line);
        print_answer(config, &answer);
    }
    Ok(())
}

fn print_history(config: &Config, limit: usize) -> Result<(), String> {
    let entries = history::load(&config.history_path, limit)?;
    if config.json {
        let items: Vec<String> = entries
            .iter()
            .map(|e| {
                format!(
                    "{{\"ts\":{},\"kind\":\"{}\",\"text\":\"{}\"}}",
                    e.ts,
                    ollama::json_escape(&e.kind),
                    ollama::json_escape(&e.text)
                )
            })
            .collect();
        println!("{{\"ok\":true,\"history\":[{}]}}", items.join(","));
    } else if entries.is_empty() {
        println!("(historia pusta)");
    } else {
        for e in &entries {
            println!("{} [{}] {}", e.ts, e.kind, e.text);
        }
    }
    Ok(())
}

fn take_flag(rest: &[String], flag: &str) -> (bool, Vec<String>) {
    let mut found = false;
    let mut out = Vec::new();
    for arg in rest {
        if arg == flag {
            found = true;
        } else {
            out.push(arg.clone());
        }
    }
    (found, out)
}

fn take_value_flag(rest: &[String], flag: &str) -> Result<(Option<String>, Vec<String>), String> {
    let mut value = None;
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == flag {
            i += 1;
            value = Some(
                rest.get(i)
                    .cloned()
                    .ok_or_else(|| format!("{flag} wymaga wartości"))?,
            );
        } else if let Some(v) = rest[i].strip_prefix(&format!("{flag}=")) {
            value = Some(v.to_string());
        } else {
            out.push(rest[i].clone());
        }
        i += 1;
    }
    Ok((value, out))
}

fn repo_root_arg(root: &Option<String>) -> Result<PathBuf, String> {
    if let Some(root) = root {
        return Ok(PathBuf::from(root));
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    tester::find_repo_root(&cwd)
        .ok_or_else(|| "nie znaleziono korzenia repo (podaj --root KATALOG_REPO)".to_string())
}

fn cmd_clamav(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (no_recursive, rest) = take_flag(&rest, "--no-recursive");
    let (_recursive, rest) = take_flag(&rest, "--recursive");
    let (quarantine, rest) = take_value_flag(&rest, "--quarantine")?;
    for arg in &rest {
        if arg.starts_with("--") {
            return Err(format!("clamav: nieznana opcja {arg}"));
        }
    }
    let path = rest
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let home = config.ai_home();
    let report = clamav::scan_path(
        &path,
        !no_recursive,
        quarantine.as_deref().map(PathBuf::from).as_deref(),
        Some(&home),
        lang,
    );
    record(config, "clamav", &path.to_string_lossy());
    if json {
        println!("{}", clamav::report_json(&report));
    } else {
        println!("{}", clamav::format_report(&report, lang));
    }
    Ok(report.verdict.exit_code())
}

fn cmd_auditd(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let pl = lang == Lang::Pl;
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (since, rest) = take_value_flag(&rest, "--since")?;
    let home = config.ai_home();
    if rest.first().map(|s| s.as_str()) == Some("rules") {
        let (apply, rest) = take_flag(&rest[1..], "--apply");
        if !rest.is_empty() {
            return Err(format!(
                "auditd rules: nieznane argumenty: {}",
                rest.join(" ")
            ));
        }
        let root = repo_root_arg(&None).ok();
        let rules = auditd::proposed_rules(root.as_deref());
        if !apply {
            if json {
                let items: Vec<String> = rules
                    .iter()
                    .map(|r| format!("\"{}\"", ollama::json_escape(&r.join(" "))))
                    .collect();
                println!(
                    "{{\"ok\":true,\"dry_run\":true,\"rules\":[{}]}}",
                    items.join(",")
                );
            } else {
                println!("{}", auditd::format_rules(&rules, lang));
            }
            return Ok(0);
        }
        let report = auditd::apply_rules(&rules, &home, lang)?;
        record(config, "auditd-rules-apply", "");
        if json {
            println!(
                "{{\"ok\":{},\"applied\":{},\"total\":{},\"backup\":\"{}\"}}",
                report.error.is_none(),
                report.applied,
                report.total,
                ollama::json_escape(&report.backup.to_string_lossy())
            );
        } else {
            println!(
                "{}: {}/{} (backup: {}){}",
                if pl {
                    "zastosowano reguły audytu"
                } else {
                    "applied audit rules"
                },
                report.applied,
                report.total,
                report.backup.display(),
                report
                    .error
                    .as_ref()
                    .map(|_e| format!("; {}", if pl { "błąd" } else { "error" }))
                    .map(|prefix| format!("{prefix}: {}", report.error.as_deref().unwrap_or("")))
                    .unwrap_or_default()
            );
        }
        return Ok(if report.error.is_none() { 0 } else { 2 });
    }
    for arg in &rest {
        if arg.starts_with("--") {
            return Err(format!("auditd: nieznana opcja {arg}"));
        }
    }
    let report = auditd::audit(since.as_deref().unwrap_or("today"), Some(&home), lang);
    record(config, "auditd", &report.since);
    if json {
        println!("{}", auditd::report_json(&report));
    } else {
        println!("{}", auditd::format_report(&report, lang));
    }
    Ok(report.verdict.exit_code())
}

fn cmd_wazuh(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let pl = lang == Lang::Pl;
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (alerts, rest) = take_value_flag(&rest, "--alerts")?;
    let home = config.ai_home();
    if rest.first().map(|s| s.as_str()) == Some("rules") {
        let (apply, rest) = take_flag(&rest[1..], "--apply");
        if !rest.is_empty() {
            return Err(format!(
                "wazuh rules: nieznane argumenty: {}",
                rest.join(" ")
            ));
        }
        if !apply {
            if json {
                println!(
                    "{{\"ok\":true,\"dry_run\":true,\"rules_xml\":\"{}\"}}",
                    ollama::json_escape(&wazuh::proposed_rules_xml())
                );
            } else {
                println!(
                    "{}",
                    if pl {
                        "proponowane reguły Wazuh dla ZLOM (XML, tylko tekst, nic nie zastosowano):"
                    } else {
                        "proposed Wazuh rules for ZLOM (XML, text only, nothing applied):"
                    }
                );
                print!("{}", wazuh::proposed_rules_xml());
                println!(
                    "{}",
                    if pl {
                        "zastosowanie tylko świadomie: zlom-ai test wazuh rules --apply (backup local_rules.xml, restart ręcznie)"
                    } else {
                        "apply only explicitly: zlom-ai test wazuh rules --apply (local_rules.xml backup, manual restart)"
                    }
                );
            }
            return Ok(0);
        }
        let report = wazuh::apply_rules(&home, lang)?;
        record(config, "wazuh-rules-apply", "");
        if json {
            println!(
                "{{\"ok\":true,\"already_present\":{},\"target\":\"{}\",\"backup\":{}}}",
                report.already_present,
                ollama::json_escape(&report.target.to_string_lossy()),
                report
                    .backup
                    .as_ref()
                    .map(|b| format!("\"{}\"", ollama::json_escape(&b.to_string_lossy())))
                    .unwrap_or_else(|| "null".into())
            );
        } else if report.already_present {
            println!(
                "{}: {} ({})",
                if pl {
                    "reguły ZLOM już obecne"
                } else {
                    "ZLOM rules already present"
                },
                report.target.display(),
                report.restart_hint
            );
        } else {
            println!(
                "{}: {} (backup: {})\n{}",
                if pl {
                    "dopisano reguły Wazuh"
                } else {
                    "appended Wazuh rules"
                },
                report.target.display(),
                report
                    .backup
                    .as_ref()
                    .map(|b| b.display().to_string())
                    .unwrap_or_default(),
                report.restart_hint
            );
        }
        return Ok(0);
    }
    for arg in &rest {
        if arg.starts_with("--") {
            return Err(format!("wazuh: nieznana opcja {arg}"));
        }
    }
    let report = wazuh::audit(
        alerts.as_deref().map(PathBuf::from).as_deref(),
        Some(&home),
        lang,
    );
    record(config, "wazuh", "");
    if json {
        println!("{}", wazuh::report_json(&report));
    } else {
        println!("{}", wazuh::format_report(&report, lang));
    }
    Ok(report.verdict.exit_code())
}

fn cmd_opendkim(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let pl = lang == Lang::Pl;
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (dns, rest) = take_flag(&rest, "--dns");
    let (config_arg, rest) = take_value_flag(&rest, "--config")?;
    let (message, rest) = take_value_flag(&rest, "--message")?;
    let home = config.ai_home();
    if rest.first().map(|s| s.as_str()) == Some("config") {
        let (apply, rest) = take_flag(&rest[1..], "--apply");
        if !rest.is_empty() {
            return Err(format!(
                "opendkim config: nieznane argumenty: {}",
                rest.join(" ")
            ));
        }
        if !apply {
            if json {
                println!(
                    "{{\"ok\":true,\"dry_run\":true,\"config\":\"{}\"}}",
                    ollama::json_escape(&opendkim::proposed_config())
                );
            } else {
                println!(
                    "{}",
                    if pl {
                        "proponowana konfiguracja OpenDKIM (tylko tekst, nic nie zapisano):"
                    } else {
                        "proposed OpenDKIM configuration (text only, nothing written):"
                    }
                );
                print!("{}", opendkim::proposed_config());
                println!(
                    "{}",
                    if pl {
                        "zapis tylko świadomie: zlom-ai test opendkim config --apply (backup, kluczy nie generuję, usług nie restartuję)"
                    } else {
                        "write only explicitly: zlom-ai test opendkim config --apply (backup, no key generation, no service restart)"
                    }
                );
            }
            return Ok(0);
        }
        let target = config_arg
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/etc/opendkim.conf"));
        let report = opendkim::apply_config(&target, &home, lang)?;
        record(config, "opendkim-config-apply", &target.to_string_lossy());
        if json {
            println!(
                "{{\"ok\":true,\"target\":\"{}\",\"backup\":\"{}\"}}",
                ollama::json_escape(&report.target.to_string_lossy()),
                ollama::json_escape(&report.backup.to_string_lossy())
            );
        } else {
            println!(
                "{}: {} (backup: {})\n{}",
                if pl {
                    "zapisano konfigurację OpenDKIM"
                } else {
                    "wrote OpenDKIM configuration"
                },
                report.target.display(),
                report.backup.display(),
                report.genkey_hint
            );
        }
        return Ok(0);
    }
    for arg in &rest {
        if arg.starts_with("--") {
            return Err(format!("opendkim: nieznana opcja {arg}"));
        }
    }
    let report = opendkim::audit(
        config_arg.as_deref().map(PathBuf::from).as_deref(),
        message.as_deref().map(PathBuf::from).as_deref(),
        dns,
        Some(&home),
        lang,
    );
    record(config, "opendkim", "");
    if json {
        println!("{}", opendkim::report_json(&report));
    } else {
        println!("{}", opendkim::format_report(&report, lang));
    }
    Ok(report.verdict.exit_code())
}

fn cmd_meth(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (root_arg, rest) = take_value_flag(&rest, "--root")?;
    for arg in &rest {
        if arg.starts_with("--") {
            return Err(format!("meth: nieznana opcja {arg}"));
        }
    }
    if rest.len() > 1 {
        return Err("meth: jedna ścieżka albo żadna (binarki ekosystemu)".into());
    }
    let home = config.ai_home();
    let root = repo_root_arg(&root_arg).ok();
    let target = rest.first().map(PathBuf::from);
    let report = meth::analyze(target.as_deref(), root.as_deref(), Some(&home), lang);
    record(config, "meth", "");
    if json {
        println!("{}", meth::report_json(&report));
    } else {
        println!("{}", meth::format_report(&report, lang));
    }
    Ok(report.verdict.exit_code())
}

fn cmd_test(config: &Config, rest: &[String]) -> Result<i32, String> {
    match rest.first().map(|s| s.as_str()) {
        Some("clamav") | Some("antywirus") => return cmd_clamav(config, &rest[1..]),
        Some("auditd") => return cmd_auditd(config, &rest[1..]),
        Some("wazuh") => return cmd_wazuh(config, &rest[1..]),
        Some("opendkim") => return cmd_opendkim(config, &rest[1..]),
        Some("meth") => return cmd_meth(config, &rest[1..]),
        _ => {}
    }
    let lang = config.lang.unwrap_or(Lang::Pl);
    let pl = lang == Lang::Pl;
    let home = config.ai_home();
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (root_arg, rest) = take_value_flag(&rest, "--root")?;
    let (fail_fast, rest) = take_flag(&rest, "--fail-fast");
    let (apply, rest) = take_flag(&rest, "--apply");
    let (rounds_arg, rest) = take_value_flag(&rest, "--rounds")?;
    let sub = rest.first().map(|s| s.as_str());
    match sub {
        Some("modules") | Some("moduly") | Some("moduły") => {
            let root = repo_root_arg(&root_arg).ok();
            if json {
                let items: Vec<String> = tester::modules()
                    .iter()
                    .map(|m| {
                        format!(
                            "{{\"name\":\"{}\",\"dir\":\"{}\"}}",
                            ollama::json_escape(m.name),
                            ollama::json_escape(m.dir)
                        )
                    })
                    .collect();
                println!("{{\"ok\":true,\"modules\":[{}]}}", items.join(","));
            } else {
                for module in tester::modules() {
                    let command = match module.kind {
                        tester::ModuleKind::Clamav => "zlom-ai test clamav .".to_string(),
                        tester::ModuleKind::Auditd => "zlom-ai test auditd".to_string(),
                        tester::ModuleKind::Wazuh => "zlom-ai test wazuh".to_string(),
                        tester::ModuleKind::Opendkim => "zlom-ai test opendkim".to_string(),
                        tester::ModuleKind::Meth => "zlom-ai test meth".to_string(),
                        tester::ModuleKind::Project => root
                            .as_ref()
                            .and_then(|r| tester::test_command(&r.join(module.dir)).ok())
                            .map(|spec| spec.display())
                            .unwrap_or_else(|| "cargo test --offline".into()),
                    };
                    println!(
                        "  {:<14} {:<24} {} — {}",
                        module.name,
                        module.dir,
                        command,
                        if pl { module.desc_pl } else { module.desc_en }
                    );
                }
                println!(
                    "{}",
                    if pl {
                        "wybór komendy: cola test --offline, gdy cola jest dostępna i projekt ma Cargo.rdza; inaczej cargo test --offline"
                    } else {
                        "command choice: cola test --offline when cola is available and the project has Cargo.rdza; otherwise cargo test --offline"
                    }
                );
            }
            Ok(0)
        }
        Some("apps") | Some("aplikacje") => {
            if json {
                let items: Vec<String> = tester::apps()
                    .iter()
                    .map(|a| format!("\"{}\"", a.name))
                    .collect();
                println!("{{\"ok\":true,\"apps\":[{}]}}", items.join(","));
            } else {
                for app in tester::apps() {
                    println!(
                        "  {:<18} {}",
                        app.name,
                        if pl { app.desc_pl } else { app.desc_en }
                    );
                }
            }
            Ok(0)
        }
        Some("app") => {
            let name = rest
                .get(1)
                .ok_or_else(|| "test app wymaga nazwy: zlom-ai test app buggy-rust".to_string())?;
            let root = repo_root_arg(&root_arg).ok();
            let result = tester::run_app(name, &home, root.as_deref(), apply, lang)?;
            record(config, "test-app", name);
            if json {
                println!(
                    "{{\"ok\":{},\"app\":\"{}\",\"work_dir\":\"{}\",\"before_success\":{},\"after_success\":{}}}",
                    result.success(),
                    ollama::json_escape(&result.name),
                    ollama::json_escape(&result.work_dir.to_string_lossy()),
                    result.before.success,
                    result
                        .after
                        .as_ref()
                        .map(|a| a.success.to_string())
                        .unwrap_or_else(|| "null".into())
                );
            } else {
                println!("{}", tester::format_app_result(&result, lang));
            }
            Ok(if result.success() { 0 } else { 1 })
        }
        Some("report") | Some("raport") => {
            let report = tester::last_report(&home)?;
            if json {
                println!(
                    "{{\"ok\":true,\"report\":\"{}\"}}",
                    ollama::json_escape(&report)
                );
            } else {
                print!("{report}");
            }
            Ok(0)
        }
        Some("fix") => {
            let rounds: usize = rounds_arg
                .as_deref()
                .map(|v| v.parse().map_err(|_| format!("--rounds: zła liczba {v:?}")))
                .transpose()?
                .unwrap_or(3);
            if rest.get(1).map(|s| s.as_str()) == Some("app") {
                let name = rest
                    .get(2)
                    .ok_or_else(|| "test fix app wymaga nazwy aplikacji".to_string())?;
                let root = repo_root_arg(&root_arg).ok();
                let work = tester::copy_app(name, &home, root.as_deref())?;
                let report = fixer::test_fix_loop(&work, apply, rounds, lang, &home)?;
                record(config, "test-fix-app", name);
                if json {
                    println!(
                        "{{\"ok\":{},\"app\":\"{}\",\"work_dir\":\"{}\",\"rounds\":{}}}",
                        report.success,
                        ollama::json_escape(name),
                        ollama::json_escape(&work.to_string_lossy()),
                        report.rounds.len()
                    );
                } else {
                    println!(
                        "{} {} ({}: {})",
                        if pl {
                            "pętla test-fix aplikacji"
                        } else {
                            "test-fix loop for app"
                        },
                        name,
                        if pl { "kopia robocza" } else { "work copy" },
                        work.display()
                    );
                    println!("{}", fixer::format_loop_report(&report, lang));
                }
                return Ok(if report.success { 0 } else { 1 });
            }
            let path = rest
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            let report = fixer::test_fix_loop(&path, apply, rounds, lang, &home)?;
            record(config, "test-fix", &path.to_string_lossy());
            if json {
                println!(
                    "{{\"ok\":{},\"rounds\":{},\"applied\":{}}}",
                    report.success,
                    report.rounds.len(),
                    report.applied
                );
            } else {
                println!("{}", fixer::format_loop_report(&report, lang));
            }
            Ok(if report.success { 0 } else { 1 })
        }
        Some("run") => {
            let name = rest
                .get(1)
                .ok_or_else(|| "test run wymaga modułu: zlom-ai test run cx80".to_string())?;
            let module = tester::module_by_name(name)
                .ok_or_else(|| format!("nieznany moduł {name:?} (zlom-ai test modules)"))?;
            let root = repo_root_arg(&root_arg)?;
            let result = tester::run_module(module, &root, Some(&home), lang);
            let _ = tester::save_report(&home, std::slice::from_ref(&result), lang);
            let _ = learning::record_episode(
                &home,
                "test",
                &format!("test module {}", module.name),
                &format!("test:{}", module.name),
                result.success,
                module.name,
            );
            record(config, "test", module.name);
            if json {
                println!("{}", tester::results_json(std::slice::from_ref(&result)));
            } else {
                println!(
                    "{}",
                    tester::format_results(std::slice::from_ref(&result), lang)
                );
            }
            Ok(if result.skipped {
                if result.verdict() == "SKIP" && module.kind == tester::ModuleKind::Wazuh {
                    4
                } else {
                    3
                }
            } else if result.success {
                0
            } else {
                1
            })
        }
        Some("all") | Some("wszystkie") => {
            let root = repo_root_arg(&root_arg)?;
            let mut results = Vec::new();
            for module in tester::modules() {
                let result = tester::run_module(module, &root, Some(&home), lang);
                let success = result.success;
                results.push(result);
                if fail_fast && !success {
                    break;
                }
            }
            let _ = tester::save_report(&home, &results, lang);
            record(config, "test", "all");
            if json {
                println!("{}", tester::results_json(&results));
            } else {
                println!("{}", tester::format_results(&results, lang));
            }
            Ok(if results.iter().all(|r| r.success) {
                0
            } else {
                1
            })
        }
        _ => {
            // test [sciezka] albo test <modul>
            let path = rest.first().map(PathBuf::from);
            let (name, dir) = match &path {
                Some(p) if !p.exists() => {
                    if let Some(module) = tester::module_by_name(&p.to_string_lossy()) {
                        let root = repo_root_arg(&root_arg)?;
                        (module.name.to_string(), root.join(module.dir))
                    } else {
                        return Err(format!("test: nie ma ścieżki ani modułu {p:?}"));
                    }
                }
                Some(p) => (
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "projekt".into()),
                    p.clone(),
                ),
                None => ("projekt".to_string(), PathBuf::from(".")),
            };
            let result = tester::run_project(&name, &dir);
            let _ = tester::save_report(&home, std::slice::from_ref(&result), lang);
            record(config, "test", &name);
            if json {
                println!("{}", tester::results_json(std::slice::from_ref(&result)));
            } else {
                println!(
                    "{}",
                    tester::format_results(std::slice::from_ref(&result), lang)
                );
            }
            Ok(if result.success { 0 } else { 1 })
        }
    }
}

fn cmd_fix(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (apply, rest) = take_flag(&rest, "--apply");
    let (_dry_run, rest) = take_flag(&rest, "--dry-run");
    let (only_arg, rest) = take_value_flag(&rest, "--only")?;
    let only = match &only_arg {
        Some(text) => fixer::parse_only(text)?,
        None => fixer::default_only(),
    };
    let path = rest
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let options = fixer::FixOptions { apply, only, lang };
    let home = config.ai_home();
    let report = fixer::fix_project(&path, &options, Some(&home))?;
    record(config, "fix", &path.to_string_lossy());
    if json {
        println!("{}", fixer::fix_json(&report));
    } else {
        println!(
            "{}",
            fixer::format_fix_report_home(&report, lang, Some(&home))
        );
    }
    let success = report.retest.as_ref().map(|r| r.success).unwrap_or(true);
    Ok(if success { 0 } else { 1 })
}

fn cmd_audit(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let pl = lang == Lang::Pl;
    let home = config.ai_home();
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let (notify, rest) = take_flag(&rest, "--notify");
    let (apply, rest) = take_flag(&rest, "--apply");
    let (once, rest) = take_flag(&rest, "--once");
    let (root_arg, rest) = take_value_flag(&rest, "--root")?;
    let (every_arg, rest) = take_value_flag(&rest, "--every")?;
    let (modules_arg, rest) = take_value_flag(&rest, "--modules")?;
    let (interval_arg, rest) = take_value_flag(&rest, "--interval")?;
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("all");
    match sub {
        "report" | "raport" => {
            let report = audit::last_audit(&home)?;
            if json {
                println!(
                    "{{\"ok\":true,\"report\":\"{}\"}}",
                    ollama::json_escape(&report)
                );
            } else {
                print!("{report}");
                if !report.ends_with('\n') {
                    println!();
                }
            }
            Ok(0)
        }
        "history" | "historia" => {
            let limit: usize = rest
                .get(1)
                .map(|v| {
                    v.parse()
                        .map_err(|_| format!("audit history: zła liczba {v:?}"))
                })
                .transpose()?
                .unwrap_or(20);
            let items = audit::audit_history(&home, limit);
            if json {
                let list: Vec<String> = items
                    .iter()
                    .map(|i| format!("\"{}\"", ollama::json_escape(i)))
                    .collect();
                println!("{{\"ok\":true,\"audits\":[{}]}}", list.join(","));
            } else if items.is_empty() {
                println!(
                    "{}",
                    if pl {
                        "brak audytów — uruchom: zlom-ai audit all"
                    } else {
                        "no audits yet — run: zlom-ai audit all"
                    }
                );
            } else {
                for item in &items {
                    println!("  {item}");
                }
            }
            Ok(0)
        }
        "schedule" | "harmonogram" => {
            let action = rest.get(1).map(|s| s.as_str());
            match action {
                Some("status") => {
                    let sched = audit::load_schedule(&home);
                    if json {
                        println!(
                            "{{\"ok\":true,\"enabled\":{},\"every\":\"{}\",\"scope\":\"{}\",\"backend\":\"{}\",\"notify\":{},\"last_run\":{},\"next_run\":{},\"last_verdict\":\"{}\",\"missed\":{}}}",
                            sched.enabled,
                            sched.every.code(),
                            ollama::json_escape(&sched.scope),
                            sched.backend,
                            sched.notify,
                            sched.last_run,
                            sched.next_run,
                            sched.last_verdict,
                            audit::missed_runs(&sched, audit::now_secs())
                        );
                    } else {
                        println!("{}", audit::format_schedule(&sched, lang));
                    }
                    Ok(0)
                }
                Some("off") | Some("wylacz") | Some("wyłącz") => {
                    let detail = audit::disable_schedule(&home)?;
                    record(config, "audit-schedule", "off");
                    println!("{detail}");
                    Ok(0)
                }
                _ => {
                    let every = audit::Every::parse(every_arg.as_deref().ok_or(
                        "audit schedule wymaga --every 6h|12h|daily|weekly (albo status|off)",
                    )?)?;
                    let scope = audit::Scope::parse(modules_arg.as_deref().unwrap_or("all"))?;
                    let plan = audit::plan_schedule(every, &scope, notify);
                    if !apply {
                        if json {
                            println!(
                                "{{\"ok\":true,\"dry_run\":true,\"backend\":\"{}\",\"command\":\"{}\"}}",
                                plan.backend,
                                ollama::json_escape(&plan.command.join(" "))
                            );
                        } else {
                            println!(
                                "{} (dry-run, nic nie zapisałem): backend {}, {}",
                                if pl {
                                    "harmonogram audytu"
                                } else {
                                    "audit schedule"
                                },
                                plan.backend,
                                plan.description
                            );
                            println!("  {}", plan.command.join(" "));
                            println!(
                                "{}",
                                if pl {
                                    "włącz świadomie: dodaj --apply"
                                } else {
                                    "enable explicitly: add --apply"
                                }
                            );
                        }
                        return Ok(0);
                    }
                    let (sched, plan, detail) =
                        audit::apply_schedule(&home, every, &scope, notify)?;
                    record(
                        config,
                        "audit-schedule",
                        &format!("{} {}", every.code(), scope.code()),
                    );
                    if json {
                        println!(
                            "{{\"ok\":true,\"backend\":\"{}\",\"every\":\"{}\",\"scope\":\"{}\",\"next_run\":{},\"detail\":\"{}\"}}",
                            plan.backend,
                            every.code(),
                            scope.code(),
                            sched.next_run,
                            ollama::json_escape(&detail)
                        );
                    } else {
                        println!(
                            "{}: co {}, zakres {}, backend {} — {detail}",
                            if pl {
                                "harmonogram audytu włączony"
                            } else {
                                "audit schedule enabled"
                            },
                            every.code(),
                            scope.code(),
                            plan.backend
                        );
                        println!("{}", audit::format_schedule(&sched, lang));
                    }
                    Ok(0)
                }
            }
        }
        "daemon" => {
            let interval: Option<u64> = interval_arg
                .as_deref()
                .map(|v| {
                    v.parse()
                        .map_err(|_| format!("--interval: zła liczba {v:?}"))
                })
                .transpose()?;
            let root = repo_root_arg(&root_arg)?;
            record(config, "audit-daemon", if once { "once" } else { "loop" });
            audit::daemon(&home, &root, lang, interval, once, notify)
        }
        _ => {
            let scope = audit::Scope::parse(sub)?;
            let root = repo_root_arg(&root_arg)?;
            let report = audit::run_audit(&scope, &root, &home, lang, true);
            record(config, "audit", &scope.code());
            if notify
                && audit::should_notify(
                    true,
                    report.verdict,
                    report
                        .previous_verdict
                        .as_deref()
                        .and_then(audit::AuditVerdict::parse),
                )
            {
                eprintln!("{}", audit::notify(&report, lang));
            }
            if json {
                println!("{}", audit::report_json(&report));
            } else {
                println!("{}", audit::format_report(&report, lang));
            }
            Ok(report.verdict.exit_code())
        }
    }
}

fn cmd_learn(config: &Config, rest: &[String]) -> Result<i32, String> {
    let lang = config.lang.unwrap_or(Lang::Pl);
    let pl = lang == Lang::Pl;
    let home = config.ai_home();
    let (json_flag, rest) = take_flag(rest, "--json");
    let json = config.json || json_flag;
    let sub = rest.first().map(|s| s.as_str()).unwrap_or("stats");
    let args = if rest.is_empty() { &[][..] } else { &rest[1..] };
    match sub {
        "stats" | "statystyki" => {
            if json {
                println!("{}", learning::stats_json(&home));
            } else {
                println!("{}", learning::stats_text(&home, lang));
            }
            Ok(0)
        }
        "index" | "indeks" => {
            let root = match args.first() {
                Some(dir) => PathBuf::from(dir),
                None => repo_root_arg(&None).unwrap_or_else(|_| PathBuf::from(".")),
            };
            let report = learning::build_index(&home, &root)?;
            record(config, "learn-index", &root.to_string_lossy());
            if json {
                println!(
                    "{{\"ok\":true,\"docs\":{},\"scanned\":{},\"reused\":{},\"changed\":{},\"root\":\"{}\"}}",
                    report.docs,
                    report.scanned,
                    report.reused,
                    report.changed,
                    ollama::json_escape(&report.root.to_string_lossy())
                );
            } else {
                println!(
                    "{}: {} {} ({} {}, {} {}, {} {})",
                    if pl { "indeks BM25" } else { "BM25 index" },
                    report.docs,
                    if pl { "dokumentów" } else { "documents" },
                    report.scanned,
                    if pl { "przeskanowano" } else { "scanned" },
                    report.reused,
                    if pl { "bez zmian" } else { "unchanged" },
                    report.changed,
                    if pl { "zmienionych" } else { "changed" }
                );
            }
            Ok(0)
        }
        "teach" | "naucz" => {
            if args.is_empty() {
                return Err("learn teach wymaga: \"fraza => odpowiedź\"".into());
            }
            let text = learning::teach(&home, &args.join(" "), lang)?;
            println!("{text}");
            Ok(0)
        }
        "forget" | "zapomnij" => {
            if args.is_empty() {
                return Err("learn forget wymaga frazy albo --all".into());
            }
            let text = learning::forget(&home, &args.join(" "), lang)?;
            println!("{text}");
            Ok(0)
        }
        "unknown" | "niewiadome" => {
            let unknown = learning::load_unknown(&home);
            if json {
                let items: Vec<String> = unknown
                    .iter()
                    .map(|q| format!("\"{}\"", ollama::json_escape(q)))
                    .collect();
                println!("{{\"ok\":true,\"unknown\":[{}]}}", items.join(","));
            } else if unknown.is_empty() {
                println!(
                    "{}",
                    if pl {
                        "(brak pytań bez odpowiedzi)"
                    } else {
                        "(no unanswered questions)"
                    }
                );
            } else {
                for question in &unknown {
                    println!("  {question}");
                }
            }
            Ok(0)
        }
        "good" | "bad" => {
            let text = learning::feedback(&home, sub == "good", lang)?;
            println!("{text}");
            Ok(0)
        }
        "export" | "eksport" => {
            let path = args
                .first()
                .ok_or_else(|| "learn export wymaga pliku .rdza".to_string())?;
            println!("{}", learning::export_learning(&home, &PathBuf::from(path))?);
            Ok(0)
        }
        "import" => {
            let path = args
                .first()
                .ok_or_else(|| "learn import wymaga pliku .rdza".to_string())?;
            println!("{}", learning::import_learning(&home, &PathBuf::from(path))?);
            Ok(0)
        }
        other => Err(format!(
            "nieznana akcja learn {other:?} (stats|index|teach|forget|unknown|good|bad|export|import)"
        )),
    }
}

fn run(parsed: Parsed) -> Result<i32, String> {
    let config = &parsed.config;
    let args = &parsed.args;
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        println!("{}", usage());
        return Ok(0);
    };
    let rest = &args[1..];
    match cmd {
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Ok(0)
        }
        "--version" | "-V" | "version" => {
            println!("zlom-ai {VERSION}");
            Ok(0)
        }
        "ask" | "zapytaj" => {
            if rest.is_empty() {
                return Err("ask wymaga pytania: zlom-ai ask \"czym jest RDZA?\"".into());
            }
            let question = rest.join(" ");
            let answer = answer_question(config, &question)?;
            record(config, "ask", &question);
            print_answer(config, &answer);
            Ok(0)
        }
        "chat" | "czat" => {
            cmd_chat(config)?;
            Ok(0)
        }
        "doctor" | "diagnoza" => {
            let probe = rest.iter().any(|a| a == "--probe");
            let unknown: Vec<&String> = rest.iter().filter(|a| *a != "--probe").collect();
            if !unknown.is_empty() {
                return Err(format!("doctor: nieznane argumenty: {}", unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ")));
            }
            let lang = config.lang.unwrap_or(Lang::Pl);
            let checks = doctor::doctor(config, probe, lang);
            if config.json {
                let items: Vec<String> = checks
                    .iter()
                    .map(|c| {
                        format!(
                            "{{\"name\":\"{}\",\"status\":\"{}\",\"detail\":\"{}\"}}",
                            ollama::json_escape(&c.name),
                            c.status.code(),
                            ollama::json_escape(&c.detail)
                        )
                    })
                    .collect();
                println!("{{\"ok\":{},\"checks\":[{}]}}", !doctor::has_fail(&checks), items.join(","));
            } else {
                println!("{}", doctor::format_doctor(&checks, lang));
            }
            Ok(if doctor::has_fail(&checks) { 1 } else { 0 })
        }
        "explain" | "wyjasnij" => {
            let parts: &[String] = match rest.first().map(|s| s.as_str()) {
                Some("command") | Some("komenda") => &rest[1..],
                _ => rest,
            };
            if parts.is_empty() {
                return Err("explain command wymaga komendy: zlom-ai explain command ls -la".into());
            }
            let command = parts.join(" ");
            let lang = config.lang.unwrap_or(Lang::Pl);
            let explanation = explain_command(&command, lang);
            record(config, "explain", &command);
            if config.json {
                let warnings: Vec<String> = explanation
                    .warnings
                    .iter()
                    .map(|w| format!("\"{}\"", ollama::json_escape(w)))
                    .collect();
                println!(
                    "{{\"ok\":true,\"command\":\"{}\",\"explanation\":\"{}\",\"warnings\":[{}]}}",
                    ollama::json_escape(&command),
                    ollama::json_escape(&explanation.text),
                    warnings.join(",")
                );
            } else {
                println!("{}", explanation.text);
            }
            Ok(0)
        }
        "suggest" | "podpowiedz" => {
            let context = rest.join(" ");
            let lang = config.lang_for(&context);
            let cwd = std::env::current_dir().ok();
            let mut suggestions = suggest(&context, cwd.as_deref(), lang);
            // Samonauka: dopisz nauczoną skuteczność najlepszej
            // reguły poprawek, gdy są dane z epizodów.
            let weights = learning::load_weights(&config.ai_home());
            if let Some(best) = weights
                .iter()
                .filter(|w| !w.rule.starts_with("answer"))
                .max_by(|a, b| {
                    a.effectiveness(u64::MAX / 2)
                        .partial_cmp(&b.effectiveness(u64::MAX / 2))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            {
                if best.trials() > 0 {
                    suggestions.push(format!(
                        "zlom-ai learn stats   # nauczona skuteczność reguły {}: {}/{}",
                        best.rule,
                        best.successes,
                        best.trials()
                    ));
                }
            }
            record(config, "suggest", &context);
            if config.json {
                let items: Vec<String> = suggestions
                    .iter()
                    .map(|s| format!("\"{}\"", ollama::json_escape(s)))
                    .collect();
                println!("{{\"ok\":true,\"suggestions\":[{}]}}", items.join(","));
            } else {
                for s in &suggestions {
                    println!("  {s}");
                }
            }
            Ok(0)
        }
        "history" | "historia" => match rest.first().map(|s| s.as_str()) {
            Some("clear") | Some("wyczysc") => {
                let existed = history::clear(&config.history_path)?;
                if config.json {
                    println!("{{\"ok\":true,\"cleared\":{existed}}}");
                } else if existed {
                    println!("historia wyczyszczona: {}", config.history_path.display());
                } else {
                    println!("historia była pusta (brak pliku)");
                }
                Ok(0)
            }
            Some(n) => {
                let limit: usize = n
                    .parse()
                    .map_err(|_| format!("history: zła liczba wpisów {n:?} (history [ile]|clear)"))?;
                print_history(config, limit)?;
                Ok(0)
            }
            None => {
                print_history(config, 20)?;
                Ok(0)
            }
        },
        "knowledge" | "wiedza" => {
            let lang = config.lang.unwrap_or(Lang::Pl);
            let extra = load_extra(config)?;
            if config.json {
                let topics: Vec<String> = knowledge::entries()
                    .iter()
                    .map(|e| {
                        format!(
                            "\"{}\"",
                            ollama::json_escape(match lang {
                                Lang::Pl => e.topic_pl,
                                Lang::En => e.topic_en,
                            })
                        )
                    })
                    .collect();
                println!("{{\"ok\":true,\"topics\":[{}],\"extra_entries\":{}}}", topics.join(","), extra.len());
            } else {
                for e in knowledge::entries() {
                    println!(
                        "  {}",
                        match lang {
                            Lang::Pl => e.topic_pl,
                            Lang::En => e.topic_en,
                        }
                    );
                }
                if !extra.is_empty() {
                    println!("  (+ {} wpisów z pliku wiedzy)", extra.len());
                }
            }
            Ok(0)
        }
        "privacy" | "prywatnosc" => {
            let lang = config.lang.unwrap_or(Lang::Pl);
            let answer = knowledge::ask("prywatność", lang, &[]);
            print_answer(config, &answer);
            Ok(0)
        }
        "test" | "testuj" => cmd_test(config, rest),
        "clamav" | "antywirus" => cmd_clamav(config, rest),
        "auditd" => cmd_auditd(config, rest),
        "audit" | "audyt" => cmd_audit(config, rest),
        "wazuh" => cmd_wazuh(config, rest),
        "opendkim" => cmd_opendkim(config, rest),
        "meth" => cmd_meth(config, rest),
        "fix" | "popraw" => cmd_fix(config, rest),
        "learn" | "samonauka" => cmd_learn(config, rest),
        "naucz" => {
            let mut args = vec!["teach".to_string()];
            args.extend(rest.iter().cloned());
            cmd_learn(config, &args)
        }
        "zapomnij" => {
            let mut args = vec!["forget".to_string()];
            args.extend(rest.iter().cloned());
            cmd_learn(config, &args)
        }
        "mould" => {
            let out = mould_core::mould_command(rest)?;
            if !out.is_empty() {
                print!("{out}");
                if !out.ends_with('\n') {
                    println!();
                }
            }
            Ok(0)
        }
        other => Err(format!(
            "nieznana komenda {other:?} (ask|chat|doctor|explain|suggest|history|knowledge|privacy|mould|test|audit|clamav|auditd|wazuh|opendkim|meth|fix|learn; -h = pomoc)"
        )),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // Autostart SWAPSRV + index (porażka = ostrzeżenie, działamy dalej).
    swapsrv_autostart::ensure_for_args(&argv, "zlom-ai");
    match parse_args(&argv).and_then(run) {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("zlom-ai: {e}");
            ExitCode::from(2)
        }
    }
}
