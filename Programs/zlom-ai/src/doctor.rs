//! `doctor`: lokalna diagnostyka konfiguracji i prywatności.
//! Domyślnie niczego nie wysyła; sonda ollamy (`--probe`) działa
//! tylko na jawnie skonfigurowanym loopback.

use crate::config::{check_model_file, validate_ollama_url, Config, Lang};
use crate::{
    audit, auditd, clamav, history, knowledge, meth, mould_core, ollama, opendkim,
    swapsrv_autostart, tester, wazuh,
};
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

    // Narzędzia testów offline: cargo/cola/rustc/cx80 w PATH
    // albo cache RDZA. Brak cargo = testy Rust niedostępne,
    // brak coli/cx80 to tylko ostrzeżenie (fallbacki istnieją).
    for tool in ["cargo", "rustc", "cola", "cx80"] {
        match tester::find_program(tool) {
            Some(path) => checks.push(check(
                &format!("tool-{tool}"),
                Status::Ok,
                if pl {
                    format!("{} (testy offline dostępne)", path.display())
                } else {
                    format!("{} (offline tests available)", path.display())
                },
            )),
            None => checks.push(check(
                &format!("tool-{tool}"),
                Status::Warn,
                if pl {
                    format!("{tool} niedostępny w PATH ani cache RDZA — część testów offline nie zadziała")
                } else {
                    format!("{tool} not in PATH or the RDZA cache — some offline tests will not run")
                },
            )),
        }
    }

    // ClamAV: skaner offline; brak = ostrzeżenie ze SKIP w testach,
    // baza sygnatur aktualizowana ręcznie (freshclam), nie przez zlom-ai.
    match clamav::find_clamscan() {
        Some(path) => {
            let (status, detail) = match clamav::database_age_days() {
                Some(days) if days <= 7 => (
                    Status::Ok,
                    format!(
                        "{} (baza sygnatur: {days} dni, skan offline)",
                        path.display()
                    ),
                ),
                Some(days) => (
                    Status::Warn,
                    format!(
                        "{} (baza sygnatur: {days} dni — zaktualizuj ręcznie: freshclam)",
                        path.display()
                    ),
                ),
                None => (
                    Status::Warn,
                    format!(
                        "{} (bazy sygnatur nie znaleziono — freshclam ręcznie, online)",
                        path.display()
                    ),
                ),
            };
            checks.push(check("clamav", status, detail));
        }
        None => checks.push(check(
            "clamav",
            Status::Warn,
            clamav::install_hint(lang).to_string(),
        )),
    }

    // auditd: narzędzia Linux Audit; brak/uprawnienia = SKIP.
    match auditd::find_auditctl() {
        Some(path) => checks.push(check(
            "auditd",
            Status::Ok,
            format!(
                "{} (status/reguły tylko-do-odczytu; logi zwykle wymagają roota)",
                path.display()
            ),
        )),
        None => checks.push(check(
            "auditd",
            Status::Warn,
            auditd::install_hint(lang).to_string(),
        )),
    }

    // Wazuh: lokalna instalacja agenta/managera, bez API/sieci.
    match (
        wazuh::find_home(),
        wazuh::find_control(wazuh::find_home().as_deref()),
    ) {
        (Some(home), control) => checks.push(check(
            "wazuh",
            Status::Ok,
            format!(
                "{} (lokalnie offline{})",
                home.display(),
                control
                    .map(|c| format!(", {}", c.display()))
                    .unwrap_or_default()
            ),
        )),
        (None, Some(control)) => checks.push(check(
            "wazuh",
            Status::Warn,
            format!("{} (brak /var/ossec)", control.display()),
        )),
        (None, None) => checks.push(check(
            "wazuh",
            Status::Warn,
            wazuh::install_hint(lang).to_string(),
        )),
    }

    // OpenDKIM („OpenDKM” Armaniego rozumiane jako OpenDKIM).
    match opendkim::find_opendkim() {
        Some(path) => checks.push(check(
            "opendkim",
            Status::Ok,
            format!(
                "{} (config/nagłówek DKIM offline; DNS tylko za --dns)",
                path.display()
            ),
        )),
        None => checks.push(check(
            "opendkim",
            Status::Warn,
            opendkim::install_hint(lang).to_string(),
        )),
    }

    // Meth: metadata binarek; preferowana rdza meth, inaczej parser wbudowany.
    match meth::find_rdza(None) {
        Some(path) => checks.push(check(
            "meth",
            Status::Ok,
            format!(
                "{} (rdza meth analyze --json; metadata ELF/PE/APK offline)",
                path.display()
            ),
        )),
        None => checks.push(check(
            "meth",
            Status::Ok,
            if pl {
                "wbudowany parser metadata ELF/PE/APK (bez RDZY też działa)".to_string()
            } else {
                "built-in ELF/PE/APK metadata parser (works without RDZA too)".to_string()
            },
        )),
    }

    // Aplikacja audytująca: harmonogram + ostatni audyt.
    {
        let home = config.ai_home();
        let sched = audit::load_schedule(&home);
        checks.push(check(
            "audit-schedule",
            Status::Ok,
            audit::format_schedule(&sched, lang),
        ));
        match audit::audit_history(&home, 1).first() {
            Some(last) => checks.push(check(
                "audit-last",
                Status::Ok,
                if pl {
                    format!("ostatni audyt: {last} (zlom-ai audit report)")
                } else {
                    format!("last audit: {last} (zlom-ai audit report)")
                },
            )),
            None => checks.push(check(
                "audit-last",
                Status::Warn,
                if pl {
                    "brak audytów — uruchom: zlom-ai audit all".into()
                } else {
                    "no audits yet — run: zlom-ai audit all".into()
                },
            )),
        }
    }

    // SWAPSRV: autostart przy starcie programów + index.
    {
        let status = audit::swapsrv_status();
        let (check_status, detail) = if status.running && status.bind_localhost_only {
            (
                Status::Ok,
                format!(
                    "{} działa, autostart {}, index {} programów, bind {} (localhost)",
                    status.bind,
                    if status.autostart_enabled {
                        "on"
                    } else {
                        "off"
                    },
                    status
                        .index_programs
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| "-".into()),
                    status.bind
                ),
            )
        } else if !status.bind_localhost_only {
            (
                Status::Warn,
                format!(
                    "bind {} szerszy niż localhost (jawna konfiguracja?)",
                    status.bind
                ),
            )
        } else {
            (
                Status::Warn,
                format!(
                    "nie działa ({}); autostart {} — start przy programie ekosystemu albo: swapsrv ensure",
                    status.bind,
                    if status.autostart_enabled {
                        "on"
                    } else {
                        "off (SWAPSRV_AUTOSTART=0/config)"
                    }
                ),
            )
        };
        let _ = swapsrv_autostart::DEFAULT_BIND;
        checks.push(check("swapsrv", check_status, detail));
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
