//! `doctor`: lokalna diagnostyka konfiguracji i prywatności.
//! Domyślnie niczego nie wysyła; sonda ollamy (`--probe`) działa
//! tylko na jawnie skonfigurowanym loopback.

use crate::config::{check_model_file, validate_ollama_url, Config, Lang};
use crate::{history, knowledge, mould_core, ollama};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    pub fn code(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "fail",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
}

fn check(name: &str, status: Status, detail: String) -> Check {
    Check {
        name: name.to_string(),
        status,
        detail,
    }
}

const MOULD_SAMPLE: &str =
    "manifest {\n    name = \"zlom-ai-doctor\"\n}\nfn main[] {\n    print[42];\n}\n";

pub fn doctor(config: &Config, probe: bool, lang: Lang) -> Vec<Check> {
    let pl = lang == Lang::Pl;
    let mut checks = Vec::new();

    // Sieć / ollama
    match &config.ollama_url {
        None => checks.push(check(
            "network",
            Status::Ok,
            if pl {
                "brak konfiguracji ollamy: zero sieci, odpowiedzi z lokalnych reguł".into()
            } else {
                "no ollama configured: zero network, answers from local rules".into()
            },
        )),
        Some(url) => match validate_ollama_url(url) {
            Ok(endpoint) => {
                checks.push(check(
                    "ollama",
                    Status::Ok,
                    if pl {
                        format!("{} (tylko loopback)", endpoint.display())
                    } else {
                        format!("{} (loopback only)", endpoint.display())
                    },
                ));
                match &config.ollama_model {
                    Some(model) => checks.push(check("ollama-model", Status::Ok, model.clone())),
                    None => checks.push(check(
                        "ollama-model",
                        Status::Warn,
                        if pl {
                            "brak nazwy modelu (--ollama-model); ask użyje reguł lokalnych".into()
                        } else {
                            "no model name (--ollama-model); ask will use local rules".into()
                        },
                    )),
                }
                if probe {
                    match ollama::probe(&endpoint, Duration::from_secs(5)) {
                        Ok(detail) => checks.push(check("ollama-probe", Status::Ok, detail)),
                        Err(e) => checks.push(check("ollama-probe", Status::Warn, e)),
                    }
                }
            }
            Err(e) => checks.push(check("ollama", Status::Fail, e)),
        },
    }

    // Plik modelu (opcjonalny, lokalny)
    match &config.model_file {
        None => checks.push(check(
            "model-file",
            Status::Ok,
            if pl {
                "nie skonfigurowano (opcjonalny)".into()
            } else {
                "not configured (optional)".into()
            },
        )),
        Some(path) => match check_model_file(path) {
            Ok(info) => checks.push(check(
                "model-file",
                if info.known_extension {
                    Status::Ok
                } else {
                    Status::Warn
                },
                if pl {
                    format!(
                        "{}: {} B{}; inferencję robi lokalna ollama, nie zlom-ai",
                        info.path.display(),
                        info.size,
                        if info.known_extension {
                            String::new()
                        } else {
                            format!("; nieznane rozszerzenie .{}", info.extension)
                        }
                    )
                } else {
                    format!(
                        "{}: {} B{}; inference is done by local ollama, not zlom-ai",
                        info.path.display(),
                        info.size,
                        if info.known_extension {
                            String::new()
                        } else {
                            format!("; unknown extension .{}", info.extension)
                        }
                    )
                },
            )),
            Err(e) => checks.push(check("model-file", Status::Fail, e)),
        },
    }

    // Plik wiedzy (opcjonalny, lokalny)
    match &config.knowledge_file {
        None => checks.push(check(
            "knowledge",
            Status::Ok,
            if pl {
                format!("wbudowana baza: {} tematów", knowledge::entries().len())
            } else {
                format!("built-in base: {} topics", knowledge::entries().len())
            },
        )),
        Some(path) => match knowledge::load_knowledge_file(path) {
            Ok(extra) => checks.push(check(
                "knowledge",
                Status::Ok,
                if pl {
                    format!(
                        "wbudowana baza: {} tematów + {} wpisów z {}",
                        knowledge::entries().len(),
                        extra.len(),
                        path.display()
                    )
                } else {
                    format!(
                        "built-in base: {} topics + {} entries from {}",
                        knowledge::entries().len(),
                        extra.len(),
                        path.display()
                    )
                },
            )),
            Err(e) => checks.push(check("knowledge", Status::Fail, e)),
        },
    }

    // Historia i prywatność
    if config.no_history {
        checks.push(check(
            "history",
            Status::Ok,
            if pl {
                "wyłączona (--no-history): nic nie jest zapisywane".into()
            } else {
                "disabled (--no-history): nothing is recorded".into()
            },
        ));
    } else {
        let path = &config.history_path;
        match history::mode(path) {
            Some(0o600) => checks.push(check(
                "history",
                Status::Ok,
                format!("{} (0600, tylko lokalnie)", path.display()),
            )),
            Some(mode) => checks.push(check(
                "history",
                Status::Warn,
                if pl {
                    format!("{} ma prawa {mode:04o}, oczekiwane 0600", path.display())
                } else {
                    format!("{} has mode {mode:04o}, expected 0600", path.display())
                },
            )),
            None => checks.push(check(
                "history",
                Status::Ok,
                if pl {
                    format!("{} (powstanie z prawami 0600)", path.display())
                } else {
                    format!("{} (will be created with mode 0600)", path.display())
                },
            )),
        }
    }

    // Rdzeń MOULD
    match mould_core::check_source(MOULD_SAMPLE) {
        Ok(info) => checks.push(check(
            "mould-core",
            Status::Ok,
            if pl {
                format!(
                    "parser MOULD działa (manifest: {})",
                    info.manifest_name.as_deref().unwrap_or("-")
                )
            } else {
                format!(
                    "MOULD parser works (manifest: {})",
                    info.manifest_name.as_deref().unwrap_or("-")
                )
            },
        )),
        Err(e) => checks.push(check("mould-core", Status::Fail, e)),
    }

    checks
}

pub fn has_fail(checks: &[Check]) -> bool {
    checks.iter().any(|c| c.status == Status::Fail)
}

pub fn format_doctor(checks: &[Check], lang: Lang) -> String {
    let mut lines = vec![match lang {
        Lang::Pl => "zlom-ai doctor — diagnostyka lokalna (offline):".to_string(),
        Lang::En => "zlom-ai doctor — local diagnostics (offline):".to_string(),
    }];
    for c in checks {
        let mark = match c.status {
            Status::Ok => "ok  ",
            Status::Warn => "warn",
            Status::Fail => "FAIL",
        };
        lines.push(format!("[{mark}] {}: {}", c.name, c.detail));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_offline_by_default() {
        let mut config = Config::from_env();
        config.ollama_url = None;
        config.ollama_model = None;
        config.model_file = None;
        config.knowledge_file = None;
        config.no_history = true;
        let checks = doctor(&config, false, Lang::Pl);
        assert!(!has_fail(&checks), "{checks:?}");
        assert!(checks
            .iter()
            .any(|c| c.name == "network" && c.status == Status::Ok));
        assert!(checks
            .iter()
            .any(|c| c.name == "mould-core" && c.status == Status::Ok));
    }

    #[test]
    fn doctor_rejects_remote_ollama() {
        let mut config = Config::from_env();
        config.ollama_url = Some("http://example.com:11434".into());
        config.no_history = true;
        let checks = doctor(&config, false, Lang::En);
        assert!(has_fail(&checks));
    }
}
