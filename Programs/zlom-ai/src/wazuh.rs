//! Wazuh w aplikacji testującej zlom-ai: lokalne pliki i komendy
//! agenta/managera, offline, bez Wazuh API i bez sieci.
//!
//! Zasady: tylko odczyt statusu/konfiguracji/alertów, klucze
//! `etc/client.keys` nigdy nie są czytane do raportu (tylko
//! istnieje/brak i prawa pliku), proponowane reguły ZLOM to
//! tekst XML do przejrzenia (zastosowanie tylko `rules --apply`
//! z backupem, restart usług nigdy automatycznie), nic nie
//! kasuje z logów/alertów. Brak instalacji/uprawnień = SKIP.
//! Na Termuxie/Androidzie Wazuh jest praktycznie niedostępny.
//!
//! Kody wyjścia: OK=0, WARN=1, CRITICAL=2, ERROR=3, SKIP=4.

use crate::config::Lang;
use crate::learning;
use crate::ollama::json_escape;
use crate::tester::{self, CmdSpec};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const MAX_ALERT_LINES: usize = 20_000;
pub const MAX_ALERT_BYTES: u64 = 32 * 1024 * 1024;
pub const RULES_MARKER: &str = "zlom-ai-rules-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Warn,
    Critical,
    Error,
    Skip,
}

impl Verdict {
    pub fn code(self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::Warn => "WARN",
            Verdict::Critical => "CRITICAL",
            Verdict::Error => "ERROR",
            Verdict::Skip => "SKIP",
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Verdict::Ok => 0,
            Verdict::Warn => 1,
            Verdict::Critical => 2,
            Verdict::Error => 3,
            Verdict::Skip => 4,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlertSummary {
    pub total: usize,
    pub malformed: usize,
    pub max_level: u32,
    pub warn_count: usize,
    pub critical_count: usize,
    pub by_group: BTreeMap<String, usize>,
    pub top_rules: Vec<(String, usize)>,
    pub fim_changes: Vec<String>,
    pub failed_logins: usize,
    pub sca_failed: usize,
    pub last_alerts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigInfo {
    pub exists: bool,
    pub sections: Vec<String>,
    pub manager_host: Option<String>,
    pub client_keys_exists: bool,
    pub client_keys_mode: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WazuhReport {
    pub verdict: Verdict,
    pub home: Option<PathBuf>,
    pub control: Option<PathBuf>,
    pub mode: String,
    pub services_running: usize,
    pub services_stopped: usize,
    pub config: ConfigInfo,
    pub alerts: AlertSummary,
    pub alerts_source: Option<PathBuf>,
    pub ossec_log_errors: usize,
    pub warnings: Vec<String>,
    pub duration_ms: u128,
    pub message: Option<String>,
}

pub fn install_hint(lang: Lang) -> &'static str {
    match lang {
        Lang::Pl => "Wazuh niedostępny lokalnie — Debian/Linux: zainstaluj wazuh-agent (albo managera) wg dokumentacji Wazuh i sprawdź /var/ossec; Termux/Android: Wazuh praktycznie niedostępny, moduł SKIP",
        Lang::En => "Wazuh not available locally — Debian/Linux: install wazuh-agent (or a manager) per the Wazuh documentation and check /var/ossec; Termux/Android: Wazuh practically unavailable, module SKIP",
    }
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file())
        .unwrap_or(false)
}

/// Katalog Wazuh: env ZLOM_AI_WAZUH_HOME, inaczej /var/ossec.
pub fn find_home() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("ZLOM_AI_WAZUH_HOME") {
        let path = PathBuf::from(dir);
        return if path.is_dir() { Some(path) } else { None };
    }
    let path = PathBuf::from("/var/ossec");
    if path.is_dir() {
        Some(path)
    } else {
        None
    }
}

/// Komenda sterująca: env ZLOM_AI_WAZUH_CONTROL, PATH,
/// $ZLOM_AI_WAZUH_HOME/bin, /var/ossec/bin.
pub fn find_control(home: Option<&Path>) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("ZLOM_AI_WAZUH_CONTROL") {
        let path = PathBuf::from(path);
        return if is_executable(&path) {
            Some(path)
        } else {
            None
        };
    }
    for name in ["wazuh-control", "agent_control", "ossec-control"] {
        if let Some(path) = tester::find_program(name) {
            return Some(path);
        }
        if let Some(home) = home {
            let candidate = home.join("bin").join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
        let candidate = PathBuf::from("/var/ossec/bin").join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Parser statusu `wazuh-control status` / `agent_control -i`:
/// liczy usługi running/not running, tryb z pól Status/Name.
pub fn parse_status(text: &str) -> (usize, usize) {
    let mut running = 0;
    let mut stopped = 0;
    for line in text.lines() {
        let lower = line.to_lowercase();
        if lower.contains("not running") || lower.contains("stopped") || lower.contains("inactive")
        {
            stopped += 1;
        } else if lower.contains("is running")
            || lower.contains("running...")
            || lower.contains("status: active")
            || lower.trim_end().ends_with("running")
        {
            running += 1;
        }
    }
    (running, stopped)
}

fn xml_section(text: &str, name: &str) -> bool {
    text.contains(&format!("<{name}>")) || text.contains(&format!("<{name} "))
}

fn xml_value(text: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(text[start..end].trim().to_string())
}

/// Host managera bez sekretów: wycina userinfo, port i ścieżkę.
pub fn redact_host(address: &str) -> String {
    let mut host = address.trim();
    if let Some((_, rest)) = host.split_once("://") {
        host = rest;
    }
    if let Some((_, rest)) = host.rsplit_once('@') {
        host = rest;
    }
    host = host.split('/').next().unwrap_or(host);
    if let Some(stripped) = host.strip_prefix('[') {
        if let Some((inside, _)) = stripped.split_once(']') {
            return format!("[{inside}]");
        }
    }
    host.split(':').next().unwrap_or(host).to_string()
}

/// Podstawowa walidacja etc/ossec.conf: sekcje i adres managera.
/// client.keys: tylko istnieje/brak i prawa — treść NIGDY nie
/// jest czytana.
pub fn parse_config(home: &Path) -> ConfigInfo {
    let mut info = ConfigInfo::default();
    let keys = home.join("etc/client.keys");
    info.client_keys_exists = keys.is_file();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        info.client_keys_mode = std::fs::metadata(&keys)
            .ok()
            .map(|m| m.permissions().mode() & 0o777);
    }
    let path = home.join("etc/ossec.conf");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return info;
    };
    info.exists = true;
    for section in [
        "client",
        "syscheck",
        "sca",
        "vulnerability-detector",
        "active-response",
        "remote",
        "cluster",
        "ruleset",
    ] {
        if xml_section(&text, section) {
            info.sections.push(section.to_string());
        }
    }
    info.manager_host = xml_value(&text, "address").map(|a| redact_host(&a));
    info
}

pub fn detect_mode(home: Option<&Path>, config: &ConfigInfo, control: Option<&Path>) -> String {
    if let Some(home) = home {
        if config
            .sections
            .iter()
            .any(|s| s == "remote" || s == "cluster")
            || home.join("etc/rules").is_dir() && home.join("queue/agent-info").is_dir()
        {
            return "manager".into();
        }
        if config.client_keys_exists || config.sections.iter().any(|s| s == "client") {
            return "agent".into();
        }
    }
    match control
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
    {
        Some(name) if name.contains("agent_control") => "agent".into(),
        Some(_) => "manager/agent".into(),
        None => "unknown".into(),
    }
}

// ---------------------------------------------------------------- alerts.json

fn json_number(line: &str, key: &str) -> Option<u32> {
    let needle = format!("\"{key}\"");
    let start = line.find(&needle)? + needle.len();
    let rest = line[start..].trim_start_matches([' ', '\t', ':']);
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn json_string(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = line.find(&needle)? + needle.len();
    let rest = line[start..].trim_start_matches([' ', '\t', ':']);
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => break,
            },
            other => out.push(other),
        }
    }
    None
}

fn json_string_array(line: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let Some(start) = line.find(&needle) else {
        return Vec::new();
    };
    let rest = &line[start + needle.len()..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let Some(close) = rest[open..].find(']') else {
        return Vec::new();
    };
    let inside = &rest[open + 1..open + close];
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    let mut escaped = false;
    for c in inside.chars() {
        match (&mut current, c) {
            (None, '"') => current = Some(String::new()),
            (Some(_), '"') if !escaped => {
                out.push(current.take().unwrap_or_default());
            }
            (Some(text), '\\') if !escaped => escaped = true,
            (Some(text), other) => {
                text.push(other);
                escaped = false;
            }
            _ => {}
        }
    }
    out
}

fn redact_ips(text: &str) -> String {
    // Prosta redakcja IPv4 w ostatnich alertach: a.b.c.d -> a.b.x.x
    let mut out = String::with_capacity(text.len());
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut parts = 0;
            let mut j = i;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == '.') {
                if bytes[j] == '.' {
                    parts += 1;
                }
                j += 1;
            }
            let candidate: String = bytes[start..j].iter().collect();
            if parts == 3
                && candidate.split('.').all(|p| {
                    !p.is_empty()
                        && p.len() <= 3
                        && p.parse::<u32>().map(|v| v <= 255).unwrap_or(false)
                })
            {
                let octets: Vec<&str> = candidate.split('.').collect();
                out.push_str(&format!("{}.{}.x.x", octets[0], octets[1]));
                i = j;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// Parser alerts.json (JSON lines, własny, bez zależności):
/// poziomy, grupy, top reguły, FIM, SCA, nieudane logowania,
/// ostatnie alerty z redakcją sekretów i IP.
pub fn parse_alerts(text: &str) -> AlertSummary {
    let mut summary = AlertSummary::default();
    let mut rules: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines().take(MAX_ALERT_LINES) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('{') {
            summary.malformed += 1;
            continue;
        }
        let level = json_number(line, "level").unwrap_or(0);
        summary.total += 1;
        summary.max_level = summary.max_level.max(level);
        if level >= 12 {
            summary.critical_count += 1;
        } else if level >= 7 {
            summary.warn_count += 1;
        }
        let groups = json_string_array(line, "groups");
        let description = json_string(line, "description").unwrap_or_default();
        let mut classified: Vec<String> = groups.clone();
        let lower = format!("{} {}", groups.join(" "), description).to_lowercase();
        for (needle, group) in [
            ("syscheck", "fim"),
            ("fim", "fim"),
            ("sca", "sca"),
            ("vulnerab", "vulnerability"),
            ("authentication", "authentication"),
            ("clamav", "clamav"),
            ("audit", "audit"),
        ] {
            if lower.contains(needle) && !classified.iter().any(|g| g == group) {
                classified.push(group.to_string());
            }
        }
        for group in classified {
            *summary.by_group.entry(group).or_default() += 1;
        }
        let rule_id = json_string(line, "id").unwrap_or_else(|| "?".into());
        let rule_key = if description.is_empty() {
            rule_id
        } else {
            format!("{rule_id} {description}")
        };
        *rules.entry(rule_key).or_default() += 1;
        if lower.contains("syscheck") || lower.contains("fim") {
            if let Some(path) = json_string(line, "path") {
                if !summary.fim_changes.contains(&path) && summary.fim_changes.len() < 20 {
                    summary.fim_changes.push(path);
                }
            }
        }
        if lower.contains("authentication") && (lower.contains("fail") || lower.contains("invalid"))
        {
            summary.failed_logins += 1;
        }
        if lower.contains("sca") && lower.contains("fail") {
            summary.sca_failed += 1;
        }
        if level >= 7 {
            let when = json_string(line, "timestamp").unwrap_or_default();
            let full = json_string(line, "full_log").unwrap_or_default();
            let entry =
                learning::redact_secrets(&format!("{when} level={level} {description} {full}"));
            summary
                .last_alerts
                .push(redact_ips(entry.trim()).chars().take(240).collect());
            if summary.last_alerts.len() > 10 {
                summary.last_alerts.remove(0);
            }
        }
    }
    let mut top: Vec<(String, usize)> = rules.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top.truncate(5);
    summary.top_rules = top;
    summary
}

fn read_tail(path: &Path, max_lines: usize) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    Some(lines[start..].join("\n"))
}

fn permission_denied(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("permission denied") || lower.contains("operation not permitted")
}

/// Audyt Wazuh tylko-do-odczytu z lokalnych plików/komend.
/// `alerts_override` = własny plik alerts.json do parsowania
/// (działa też bez instalacji, np. aplikacja testowa).
pub fn audit(alerts_override: Option<&Path>, home: Option<&Path>, lang: Lang) -> WazuhReport {
    let started = Instant::now();
    let pl = lang == Lang::Pl;
    let wazuh_home = find_home();
    let control = find_control(wazuh_home.as_deref());
    let mut report = WazuhReport {
        verdict: Verdict::Skip,
        home: wazuh_home.clone(),
        control: control.clone(),
        mode: "unknown".into(),
        services_running: 0,
        services_stopped: 0,
        config: ConfigInfo::default(),
        alerts: AlertSummary::default(),
        alerts_source: None,
        ossec_log_errors: 0,
        warnings: Vec::new(),
        duration_ms: 0,
        message: None,
    };
    if wazuh_home.is_none() && control.is_none() && alerts_override.is_none() {
        report.message = Some(install_hint(lang).to_string());
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    }
    let mut denied = false;
    if let Some(dir) = &wazuh_home {
        report.config = parse_config(dir);
        if report.config.client_keys_exists {
            if let Some(mode) = report.config.client_keys_mode {
                if mode & 0o077 != 0 {
                    report.warnings.push(format!(
                        "etc/client.keys ma prawa {mode:04o} (oczekiwane 0640/0600; treści nie czytałem)"
                    ));
                }
            }
        }
    }
    report.mode = detect_mode(wazuh_home.as_deref(), &report.config, control.as_deref());
    if let Some(control_path) = &control {
        let name = control_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let args: Vec<&str> = if name.contains("agent_control") {
            vec!["-i"]
        } else {
            vec!["status"]
        };
        match tester::run_spec(&CmdSpec {
            program: control_path.to_string_lossy().into_owned(),
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            envs: tester::offline_envs(),
        }) {
            Ok(output) => {
                let combined = format!("{}\n{}", output.stdout, output.stderr);
                if permission_denied(&combined) {
                    denied = true;
                } else {
                    let (running, stopped) = parse_status(&combined);
                    report.services_running = running;
                    report.services_stopped = stopped;
                }
            }
            Err(e) => {
                report.message = Some(e);
            }
        }
    }
    // Alerty: własny plik albo logs/alerts/alerts.json.
    let alerts_path = alerts_override.map(|p| p.to_path_buf()).or_else(|| {
        wazuh_home
            .as_ref()
            .map(|dir| dir.join("logs/alerts/alerts.json"))
            .filter(|p| p.is_file())
    });
    if let Some(path) = alerts_path {
        report.alerts_source = Some(path.clone());
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_ALERT_BYTES => {
                // Za duży plik: czytaj tylko ograniczony prefiks
                // (MAX_ALERT_BYTES), nigdy całego pliku do pamięci.
                report.warnings.push(format!(
                    "alerts.json za duży ({} B > limit {MAX_ALERT_BYTES} B) — parsuję tylko pierwsze {MAX_ALERT_BYTES} B / {MAX_ALERT_LINES} linii",
                    meta.len()
                ));
                if let Ok(file) = std::fs::File::open(&path) {
                    let mut buf = Vec::new();
                    if file.take(MAX_ALERT_BYTES).read_to_end(&mut buf).is_ok() {
                        report.alerts = parse_alerts(&String::from_utf8_lossy(&buf));
                    }
                }
            }
            Ok(_) => match std::fs::read_to_string(&path) {
                Ok(text) => report.alerts = parse_alerts(&text),
                Err(e) => {
                    if permission_denied(&e.to_string()) {
                        denied = true;
                    } else {
                        report.message = Some(format!("{}: {e}", path.display()));
                    }
                }
            },
            Err(e) => {
                report.message = Some(format!("{}: {e}", path.display()));
            }
        }
    }
    if let Some(dir) = &wazuh_home {
        if let Some(tail) = read_tail(&dir.join("logs/ossec.log"), 200) {
            report.ossec_log_errors = tail
                .lines()
                .filter(|l| l.contains("ERROR") || l.contains("CRITICAL"))
                .count();
        }
    }
    if denied && report.alerts.total == 0 && report.services_running == 0 {
        report.verdict = Verdict::Skip;
        report.message = Some(install_hint(lang).to_string());
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    }
    if report.services_stopped > 0 {
        report.warnings.push(format!(
            "{}: {}",
            if pl {
                "zatrzymane usługi Wazuh"
            } else {
                "stopped Wazuh services"
            },
            report.services_stopped
        ));
    }
    if report.alerts.critical_count > 0 {
        report.warnings.push(format!(
            "{}: {} (max level {})",
            if pl {
                "alerty krytyczne"
            } else {
                "critical alerts"
            },
            report.alerts.critical_count,
            report.alerts.max_level
        ));
    }
    if report.alerts.failed_logins > 0 {
        report.warnings.push(format!(
            "{}: {}",
            if pl {
                "nieudane logowania w alertach"
            } else {
                "failed logins in alerts"
            },
            report.alerts.failed_logins
        ));
    }
    if !report.alerts.fim_changes.is_empty() {
        report.warnings.push(format!(
            "FIM: {} {}",
            report.alerts.fim_changes.len(),
            if pl {
                "zmienionych plików"
            } else {
                "changed files"
            }
        ));
    }
    report.verdict = if report.alerts.critical_count > 0 {
        Verdict::Critical
    } else if !report.warnings.is_empty() || report.alerts.warn_count > 0 {
        Verdict::Warn
    } else if report.message.is_some() && wazuh_home.is_none() && alerts_override.is_none() {
        Verdict::Error
    } else {
        Verdict::Ok
    };
    report.duration_ms = started.elapsed().as_millis();
    finish(&report, home);
    report
}

fn finish(report: &WazuhReport, home: Option<&Path>) {
    let Some(home) = home else { return };
    let _ = save_report(home, report);
    if report.verdict != Verdict::Skip {
        let _ = learning::record_episode(
            home,
            "wazuh",
            &format!(
                "wazuh mode={} alerts={} warn={} critical={} fim={}",
                report.mode,
                report.alerts.total,
                report.alerts.warn_count,
                report.alerts.critical_count,
                report.alerts.fim_changes.len()
            ),
            "wazuh:audit",
            report.verdict == Verdict::Ok,
            "wazuh",
        );
    }
}

pub fn save_report(home: &Path, report: &WazuhReport) -> Result<PathBuf, String> {
    let dir = home.join("tests");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("wazuh-report-{ts}-{}.rdza", std::process::id()));
    let text = format!(
        "# zlom-ai wazuh report {ts}\n{}\n",
        format_report(report, Lang::Pl)
    );
    learning::write_private(&path, &learning::redact_secrets(&text))?;
    learning::write_private(
        &dir.join("last.rdza"),
        &format!("{}\n", path.to_string_lossy()),
    )?;
    Ok(path)
}

pub fn format_report(report: &WazuhReport, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = vec![format!(
        "[{}] Wazuh ({}): {} {}, {} {}, {} {}, {:.1} s",
        report.verdict.code(),
        report.mode,
        report.alerts.total,
        if pl { "alertów" } else { "alerts" },
        report.alerts.warn_count,
        "warn (level>=7)",
        report.alerts.critical_count,
        if pl {
            "krytycznych (level>=12)"
        } else {
            "critical (level>=12)"
        },
        report.duration_ms as f64 / 1000.0
    )];
    if let Some(home) = &report.home {
        lines.push(format!(
            "    home: {}, {}: {}/{}, {}: {}",
            home.display(),
            if pl {
                "usługi running/stopped"
            } else {
                "services running/stopped"
            },
            report.services_running,
            report.services_stopped,
            if pl {
                "sekcje configu"
            } else {
                "config sections"
            },
            if report.config.sections.is_empty() {
                "-".to_string()
            } else {
                report.config.sections.join(",")
            }
        ));
    }
    if let Some(host) = &report.config.manager_host {
        lines.push(format!("    manager: {host}"));
    }
    lines.push(format!(
        "    client.keys: {}",
        if report.config.client_keys_exists {
            if pl {
                "istnieje (treści nie czytałem)"
            } else {
                "exists (contents not read)"
            }
        } else if pl {
            "brak"
        } else {
            "missing"
        }
    ));
    if !report.alerts.by_group.is_empty() {
        let groups: Vec<String> = report
            .alerts
            .by_group
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        lines.push(format!("    {}", groups.join(" ")));
    }
    for (rule, count) in &report.alerts.top_rules {
        lines.push(format!("    {count}× {}", learning::redact_secrets(rule)));
    }
    for path in &report.alerts.fim_changes {
        lines.push(format!("    FIM: {path}"));
    }
    for alert in &report.alerts.last_alerts {
        lines.push(format!("    {alert}"));
    }
    for warning in &report.warnings {
        lines.push(format!("    WARN: {warning}"));
    }
    if let Some(message) = &report.message {
        lines.push(format!("    {}", learning::redact_secrets(message)));
    }
    lines.join("\n")
}

pub fn report_json(report: &WazuhReport) -> String {
    let groups: Vec<String> = report
        .alerts
        .by_group
        .iter()
        .map(|(k, v)| format!("\"{}\":{}", json_escape(k), v))
        .collect();
    let warnings: Vec<String> = report
        .warnings
        .iter()
        .map(|w| format!("\"{}\"", json_escape(&learning::redact_secrets(w))))
        .collect();
    format!(
        "{{\"ok\":{},\"verdict\":\"{}\",\"exit_code\":{},\"mode\":\"{}\",\"home\":{},\"services_running\":{},\"services_stopped\":{},\"config_sections\":{},\"manager_host\":{},\"client_keys_exists\":{},\"alerts\":{},\"malformed\":{},\"max_level\":{},\"warn_count\":{},\"critical_count\":{},\"by_group\":{{{}}},\"fim_changes\":{},\"failed_logins\":{},\"sca_failed\":{},\"ossec_log_errors\":{},\"warnings\":[{}],\"duration_ms\":{},\"message\":{}}}",
        report.verdict == Verdict::Ok,
        report.verdict.code(),
        report.verdict.exit_code(),
        json_escape(&report.mode),
        report
            .home
            .as_ref()
            .map(|p| format!("\"{}\"", json_escape(&p.to_string_lossy())))
            .unwrap_or_else(|| "null".into()),
        report.services_running,
        report.services_stopped,
        report.config.sections.len(),
        report
            .config
            .manager_host
            .as_ref()
            .map(|h| format!("\"{}\"", json_escape(h)))
            .unwrap_or_else(|| "null".into()),
        report.config.client_keys_exists,
        report.alerts.total,
        report.alerts.malformed,
        report.alerts.max_level,
        report.alerts.warn_count,
        report.alerts.critical_count,
        groups.join(","),
        report.alerts.fim_changes.len(),
        report.alerts.failed_logins,
        report.alerts.sca_failed,
        report.ossec_log_errors,
        warnings.join(","),
        report.duration_ms,
        report
            .message
            .as_ref()
            .map(|m| format!("\"{}\"", json_escape(&learning::redact_secrets(m))))
            .unwrap_or_else(|| "null".into())
    )
}

// ---------------------------------------------------------------- reguły

/// Proponowane lokalne reguły Wazuh dla ekosystemu ZLOM (XML
/// do przejrzenia, dry-run; marker zapobiega duplikatom).
pub fn proposed_rules_xml() -> String {
    format!(
        r#"<!-- {RULES_MARKER}: reguły zlom-ai dla ekosystemu ZLOM (dry-run do przejrzenia) -->
<group name="zlom,">
  <rule id="100100" level="12">
    <match>FOUND</match>
    <description>ClamAV: wykryto infekcję (zlom-ai test clamav)</description>
    <group>clamav,malware,</group>
  </rule>
  <rule id="100101" level="10">
    <match>BLOCK</match>
    <description>CX80: strażnik zlom-ai zablokował pakiet</description>
    <group>cx80,guard,</group>
  </rule>
  <rule id="100102" level="10">
    <match>enabled 0</match>
    <description>auditd wyłączony (enabled 0)</description>
    <group>audit,</group>
  </rule>
  <rule id="100103" level="7">
    <match>kwarantanna</match>
    <description>zlom-ai: plik przeniesiony do kwarantanny ClamAV</description>
    <group>clamav,quarantine,</group>
  </rule>
  <rule id="100104" level="7">
    <match>zlom-ai</match>
    <description>Aktywność zlom-ai (test/fix/learn)</description>
    <group>zlom-ai,</group>
  </rule>
</group>
"#
    )
}

/// Podstawowa walidacja XML: zbilansowane group/rule i marker.
pub fn validate_rules_xml(text: &str) -> Result<(), String> {
    for tag in ["group", "rule"] {
        let open =
            text.matches(&format!("<{tag} ")).count() + text.matches(&format!("<{tag}>")).count();
        let close = text.matches(&format!("</{tag}>")).count();
        if open != close {
            return Err(format!(
                "XML: niezbilansowane <{tag}> ({open} otwartych, {close} zamkniętych)"
            ));
        }
    }
    if !text.contains("<rule ") {
        return Err("XML: brak reguł <rule>".into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApplyReport {
    pub backup: Option<PathBuf>,
    pub target: PathBuf,
    pub already_present: bool,
    pub restart_hint: String,
}

/// Zastosowanie reguł tylko po jawnym --apply: backup
/// etc/rules/local_rules.xml do ~/.zlom-ai/wazuh-backups/,
/// dopisanie bez duplikatów (marker), walidacja XML, restart
/// usług NIGDY automatycznie (tylko podpowiedź).
pub fn apply_rules(home: &Path, lang: Lang) -> Result<ApplyReport, String> {
    let pl = lang == Lang::Pl;
    let wazuh_home = find_home().ok_or_else(|| install_hint(lang).to_string())?;
    let rules_xml = proposed_rules_xml();
    validate_rules_xml(&rules_xml)?;
    let target = wazuh_home.join("etc/rules/local_rules.xml");
    let existing = std::fs::read_to_string(&target).unwrap_or_default();
    let restart_hint = if pl {
        "restart usług ręcznie po przejrzeniu reguł: wazuh-control restart (zlom-ai nigdy nie restartuje sam)".to_string()
    } else {
        "restart services manually after reviewing rules: wazuh-control restart (zlom-ai never restarts by itself)".to_string()
    };
    if existing.contains(RULES_MARKER) {
        return Ok(ApplyReport {
            backup: None,
            target,
            already_present: true,
            restart_hint,
        });
    }
    let dir = home.join("wazuh-backups");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = dir.join(format!("local_rules-{ts}-{}.xml", std::process::id()));
    learning::write_private(&backup, &existing)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let updated = if existing.trim().is_empty() {
        rules_xml
    } else {
        format!("{}\n{}", existing.trim_end(), rules_xml)
    };
    validate_rules_xml(&updated)?;
    std::fs::write(&target, updated).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(ApplyReport {
        backup: Some(backup),
        target,
        already_present: false,
        restart_hint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_alerts_levels_groups_fim() {
        let text = concat!(
            "{\"timestamp\":\"2026-12-31T08:00:00\",\"rule\":{\"level\":3,\"id\":\"550\",\"description\":\"Integrity checksum changed\",\"groups\":[\"ossec\",\"syscheck\",\"fim\"]},\"syscheck\":{\"path\":\"/etc/passwd\"},\"full_log\":\"x\"}\n",
            "{\"timestamp\":\"2026-12-31T08:01:00\",\"rule\":{\"level\":12,\"id\":\"100100\",\"description\":\"ClamAV infection FOUND\",\"groups\":[\"clamav\"]},\"full_log\":\"/tmp/zly: Trojan FOUND from 192.168.1.50 token=sekret123\"}\n",
            "{\"rule\":{\"level\":7,\"id\":\"5710\",\"description\":\"authentication failure\",\"groups\":[\"authentication\"]}}\n",
            "to nie json\n",
            "{\"rule\":{\"level\":7,\"id\":\"19007\",\"description\":\"SCA check failed\",\"groups\":[\"sca\"]}}\n"
        );
        let summary = parse_alerts(text);
        assert_eq!(summary.total, 4);
        assert_eq!(summary.malformed, 1);
        assert_eq!(summary.max_level, 12);
        assert_eq!(summary.critical_count, 1);
        assert_eq!(summary.warn_count, 2);
        assert_eq!(summary.fim_changes, vec!["/etc/passwd".to_string()]);
        assert_eq!(summary.failed_logins, 1);
        assert_eq!(summary.sca_failed, 1);
        assert_eq!(summary.by_group.get("clamav"), Some(&1));
        let debug = format!("{summary:?}");
        assert!(!debug.contains("sekret123"), "{debug}");
        assert!(!debug.contains("192.168.1.50"), "{debug}");
    }

    #[test]
    fn parse_status_and_config() {
        let (running, stopped) = parse_status(
            "wazuh-agentd is running...\nwazuh-execd is running...\nwazuh-modulesd not running...\n",
        );
        assert_eq!((running, stopped), (2, 1));
        assert_eq!(
            redact_host("https://user:haslo@manager.example:1514/x"),
            "manager.example"
        );
        assert_eq!(redact_host("10.0.0.5"), "10.0.0.5");
    }

    #[test]
    fn rules_xml_valid_and_marked() {
        let xml = proposed_rules_xml();
        validate_rules_xml(&xml).unwrap();
        assert!(xml.contains(RULES_MARKER));
        assert!(xml.contains("100100"));
        assert!(validate_rules_xml("<group><rule></group>").is_err());
    }
}
