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
use zlom_ai::{doctor, explain_command, history, mould_core, ollama, suggest};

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
ZLOM_AI_OLLAMA, ZLOM_AI_OLLAMA_MODEL.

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
    Ok(knowledge::ask(question, lang, &extra))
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
            let suggestions = suggest(&context, cwd.as_deref(), lang);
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
            "nieznana komenda {other:?} (ask|chat|doctor|explain|suggest|history|knowledge|privacy|mould; -h = pomoc)"
        )),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&argv).and_then(run) {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("zlom-ai: {e}");
            ExitCode::from(2)
        }
    }
}
