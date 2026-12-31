//! Linux Audit (auditd) w aplikacji testującej zlom-ai:
//! status, reguły i podsumowanie zdarzeń — tylko odczyt.
//!
//! Zasady: zero sieci, domyślnie żadnych zmian reguł (proponowane
//! reguły to tekst do przejrzenia; zastosowanie tylko świadomie
//! przez `rules --apply` z backupem), nic nie kasuje z logów,
//! sekrety i wrażliwe argumenty execve redagowane. Brak narzędzi
//! albo brak uprawnień (odczyt logów zwykle wymaga roota) to
//! SKIP z jasnym komunikatem. Na Termuxie/Androidzie bez roota
//! auditd jest praktycznie niedostępny — moduł głównie dla
//! Linuxa/Debiana i mówi to wprost.
//!
//! Kody wyjścia jak ClamAV: OK=0, WARN=1, ERROR=2, SKIP=3.

use crate::config::Lang;
use crate::learning;
use crate::ollama::json_escape;
use crate::tester::{self, CmdSpec};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Warn,
    Error,
    Skip,
}

impl Verdict {
    pub fn code(self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::Warn => "WARN",
            Verdict::Error => "ERROR",
            Verdict::Skip => "SKIP",
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Verdict::Ok => 0,
            Verdict::Warn => 1,
            Verdict::Error => 2,
            Verdict::Skip => 3,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuditStatus {
    pub enabled: Option<i64>,
    pub pid: Option<i64>,
    pub backlog: Option<i64>,
    pub lost: Option<i64>,
    pub rate_limit: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventSummary {
    pub total: usize,
    pub by_type: BTreeMap<String, usize>,
    pub success: usize,
    pub failed: usize,
    pub failed_logins: usize,
    pub failed_auth: usize,
    pub exec_from_tmp: Vec<String>,
    pub sensitive_changes: Vec<String>,
    pub anomalies: usize,
    pub top_executables: Vec<(String, usize)>,
    pub top_users: Vec<(String, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditReport {
    pub verdict: Verdict,
    pub since: String,
    pub auditctl: Option<PathBuf>,
    pub ausearch: Option<PathBuf>,
    pub aureport: Option<PathBuf>,
    pub status: Option<AuditStatus>,
    pub rules: Vec<String>,
    pub summary: EventSummary,
    pub warnings: Vec<String>,
    pub duration_ms: u128,
    pub message: Option<String>,
}

pub fn install_hint(lang: Lang) -> &'static str {
    match lang {
        Lang::Pl => "narzędzia auditd niedostępne albo brak uprawnień do logów (zwykle root) — Debian: apt install auditd audispd-plugins i uruchom jako root/sudo; Termux/Android bez roota: auditd praktycznie niedostępny, moduł SKIP",
        Lang::En => "auditd tools not available or no permission to read logs (usually root) — Debian: apt install auditd audispd-plugins and run as root/sudo; Termux/Android without root: auditd practically unavailable, module SKIP",
    }
}

fn find_tool(env_name: &str, name: &str) -> Option<PathBuf> {
    if let Ok(path) = std::env::var(env_name) {
        let path = PathBuf::from(path);
        let executable = std::fs::metadata(&path)
            .map(|m| m.is_file())
            .unwrap_or(false);
        return if executable { Some(path) } else { None };
    }
    tester::find_program(name)
}

pub fn find_auditctl() -> Option<PathBuf> {
    find_tool("ZLOM_AI_AUDITCTL", "auditctl")
}

pub fn find_ausearch() -> Option<PathBuf> {
    find_tool("ZLOM_AI_AUSEARCH", "ausearch")
}

pub fn find_aureport() -> Option<PathBuf> {
    find_tool("ZLOM_AI_AUREPORT", "aureport")
}

/// Parser `auditctl -s`: linie `enabled 1`, `pid 123`, itd.
pub fn parse_status(text: &str) -> AuditStatus {
    let mut status = AuditStatus::default();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Ok(value) = value.parse::<i64>() else {
            continue;
        };
        match key {
            "enabled" => status.enabled = Some(value),
            "pid" => status.pid = Some(value),
            "backlog" => status.backlog = Some(value),
            "lost" => status.lost = Some(value),
            "rate_limit" => status.rate_limit = Some(value),
            _ => {}
        }
    }
    status
}

/// Parser `auditctl -l`: reguły po jednej w linii; `No rules`
/// to pusta lista.
pub fn parse_rules(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && *l != "No rules")
        .map(learning::redact_secrets)
        .collect()
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=");
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(&stripped[..end])
    } else {
        Some(rest.split_whitespace().next().unwrap_or(""))
    }
}

fn top(map: &BTreeMap<String, usize>, limit: usize) -> Vec<(String, usize)> {
    let mut items: Vec<(String, usize)> = map.iter().map(|(k, v)| (k.clone(), *v)).collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    items.truncate(limit);
    items
}

const SENSITIVE_PATHS: &[&str] = &[
    "/etc/passwd",
    "/etc/shadow",
    "/etc/sudoers",
    "/etc/group",
    "/etc/gshadow",
];

/// Parser surowych zdarzeń ausearch (type=SYSCALL/EXECVE/PATH/
/// USER_AUTH/USER_LOGIN/ANOMALY...): liczniki, sukces/porażka,
/// nieudane logowania, exec z /tmp, zmiany plików tożsamości,
/// top programy/użytkownicy. Treść logów nie jest zachowywana
/// poza zredagowanymi nazwami programów/ścieżek anomalii.
pub fn parse_ausearch(text: &str) -> EventSummary {
    let mut summary = EventSummary::default();
    let mut executables: BTreeMap<String, usize> = BTreeMap::new();
    let mut users: BTreeMap<String, usize> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("type=") else {
            continue;
        };
        let kind = rest.split_whitespace().next().unwrap_or("").to_string();
        if kind.is_empty() {
            continue;
        }
        summary.total += 1;
        *summary.by_type.entry(kind.clone()).or_default() += 1;
        match field(line, "success") {
            Some("yes") => summary.success += 1,
            Some("no") => summary.failed += 1,
            _ => {}
        }
        let failed = field(line, "res") == Some("failed") || field(line, "success") == Some("no");
        match kind.as_str() {
            "USER_LOGIN" if failed => summary.failed_logins += 1,
            "USER_AUTH" if failed => summary.failed_auth += 1,
            "ANOMALY" | "ANOM_ABEND" | "ANOM_PROMISCUOUS" => summary.anomalies += 1,
            _ => {}
        }
        if let Some(exe) = field(line, "exe") {
            let base = exe.rsplit('/').next().unwrap_or(exe).to_string();
            *executables.entry(base).or_default() += 1;
            if (exe.starts_with("/tmp/") || exe.starts_with("/dev/shm/"))
                && !summary.exec_from_tmp.contains(&exe.to_string())
            {
                summary.exec_from_tmp.push(exe.to_string());
            }
        }
        if kind == "EXECVE" {
            if let Some(a0) = field(line, "a0") {
                if (a0.starts_with("/tmp/") || a0.starts_with("/dev/shm/"))
                    && !summary.exec_from_tmp.contains(&a0.to_string())
                {
                    summary.exec_from_tmp.push(a0.to_string());
                }
            }
        }
        if kind == "PATH" {
            if let Some(name) = field(line, "name") {
                if (SENSITIVE_PATHS.contains(&name) || name.starts_with("/etc/sudoers.d/"))
                    && !summary.sensitive_changes.contains(&name.to_string())
                {
                    summary.sensitive_changes.push(name.to_string());
                }
            }
        }
        if let Some(user) = field(line, "acct").or_else(|| field(line, "uid")) {
            if !user.is_empty() && user != "?" {
                *users.entry(user.to_string()).or_default() += 1;
            }
        }
    }
    summary.top_executables = top(&executables, 5);
    summary.top_users = top(&users, 5);
    summary
}

/// Parser `aureport --summary`: wybrane liczniki dokłada do
/// podsumowania (nieudane logowania/autoryzacje, anomalie).
pub fn parse_aureport_summary(text: &str, summary: &mut EventSummary) {
    for line in text.lines() {
        let line = line.trim();
        let Some((label, value)) = line.rsplit_once(':') else {
            continue;
        };
        let Ok(value) = value.trim().parse::<usize>() else {
            continue;
        };
        match label.trim() {
            "Number of failed logins" => summary.failed_logins = summary.failed_logins.max(value),
            "Number of failed authentications" => {
                summary.failed_auth = summary.failed_auth.max(value)
            }
            "Number of anomaly events" => summary.anomalies = summary.anomalies.max(value),
            "Number of failed syscalls" => summary.failed = summary.failed.max(value),
            _ => {}
        }
    }
}

fn permission_denied(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("permission denied")
        || lower.contains("operation not permitted")
        || lower.contains("must be root")
        || lower.contains("you must be root")
}

fn run_tool(program: &Path, args: &[&str]) -> Result<tester::CmdOutput, String> {
    tester::run_spec(&CmdSpec {
        program: program.to_string_lossy().into_owned(),
        args: args.iter().map(|a| a.to_string()).collect(),
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        envs: tester::offline_envs(),
    })
}

pub const SINCE_VALUES: &[&str] = &[
    "today",
    "yesterday",
    "recent",
    "this-week",
    "this-month",
    "this-year",
    "boot",
    "now",
];

/// Audyt auditd tylko-do-odczytu: status, reguły, zdarzenia
/// z ausearch/aureport offline. `home` = raport + epizod.
pub fn audit(since: &str, home: Option<&Path>, lang: Lang) -> AuditReport {
    let started = Instant::now();
    let pl = lang == Lang::Pl;
    let mut report = AuditReport {
        verdict: Verdict::Skip,
        since: since.to_string(),
        auditctl: find_auditctl(),
        ausearch: find_ausearch(),
        aureport: find_aureport(),
        status: None,
        rules: Vec::new(),
        summary: EventSummary::default(),
        warnings: Vec::new(),
        duration_ms: 0,
        message: None,
    };
    if !SINCE_VALUES.contains(&since) {
        report.verdict = Verdict::Error;
        report.message = Some(format!("--since: dozwolone {}", SINCE_VALUES.join("|")));
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    }
    if report.auditctl.is_none() && report.ausearch.is_none() && report.aureport.is_none() {
        report.message = Some(install_hint(lang).to_string());
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    }
    let mut denied = false;
    let mut hard_error: Option<String> = None;
    if let Some(auditctl) = report.auditctl.clone() {
        match run_tool(&auditctl, &["-s"]) {
            Ok(output) => {
                let combined = format!("{}\n{}", output.stdout, output.stderr);
                if permission_denied(&combined) {
                    denied = true;
                } else if output.success {
                    report.status = Some(parse_status(&output.stdout));
                } else if hard_error.is_none() {
                    hard_error = Some(learning::redact_secrets(combined.trim()));
                }
            }
            Err(e) => hard_error = Some(e),
        }
        match run_tool(&auditctl, &["-l"]) {
            Ok(output) => {
                let combined = format!("{}\n{}", output.stdout, output.stderr);
                if permission_denied(&combined) {
                    denied = true;
                } else if output.success {
                    report.rules = parse_rules(&output.stdout);
                }
            }
            Err(e) => {
                if hard_error.is_none() {
                    hard_error = Some(e);
                }
            }
        }
    }
    if let Some(ausearch) = report.ausearch.clone() {
        match run_tool(&ausearch, &["--start", since]) {
            Ok(output) => {
                let combined = format!("{}\n{}", output.stdout, output.stderr);
                if permission_denied(&combined) {
                    denied = true;
                } else {
                    // ausearch: 0 = są wyniki, 1 = brak wyników.
                    report.summary = parse_ausearch(&output.stdout);
                }
            }
            Err(e) => {
                if hard_error.is_none() {
                    hard_error = Some(e);
                }
            }
        }
    }
    if let Some(aureport) = report.aureport.clone() {
        if let Ok(output) = run_tool(&aureport, &["--summary"]) {
            let combined = format!("{}\n{}", output.stdout, output.stderr);
            if permission_denied(&combined) {
                denied = true;
            } else if output.success {
                parse_aureport_summary(&output.stdout, &mut report.summary);
            }
        }
    }
    if denied && report.status.is_none() && report.summary.total == 0 {
        report.verdict = Verdict::Skip;
        report.message = Some(install_hint(lang).to_string());
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    }
    // Anomalie -> WARN (heurystyka, nie SIEM).
    if let Some(status) = &report.status {
        if status.enabled == Some(0) {
            report.warnings.push(if pl {
                "audit wyłączony (enabled 0)".into()
            } else {
                "audit disabled (enabled 0)".into()
            });
        }
        if status.lost.unwrap_or(0) > 0 {
            report.warnings.push(format!(
                "{}: {}",
                if pl {
                    "zgubione zdarzenia audytu (lost)"
                } else {
                    "lost audit events"
                },
                status.lost.unwrap_or(0)
            ));
        }
    }
    let summary = &report.summary;
    if summary.failed_logins > 0 || summary.failed_auth > 0 {
        report.warnings.push(format!(
            "{}: {} {}, {} {}",
            if pl {
                "nieudane uwierzytelnienia"
            } else {
                "failed authentications"
            },
            summary.failed_logins,
            if pl { "logowań" } else { "logins" },
            summary.failed_auth,
            if pl { "autoryzacji" } else { "auth" }
        ));
    }
    for exe in &summary.exec_from_tmp {
        report.warnings.push(format!(
            "{}: {exe}",
            if pl {
                "exec z katalogu tymczasowego"
            } else {
                "exec from a temp directory"
            }
        ));
    }
    for path in &summary.sensitive_changes {
        report.warnings.push(format!(
            "{}: {path}",
            if pl {
                "zmiana pliku tożsamości/uprawnień"
            } else {
                "identity/privilege file change"
            }
        ));
    }
    if summary.anomalies > 0 {
        report.warnings.push(format!(
            "{}: {}",
            if pl {
                "zdarzenia ANOMALY"
            } else {
                "ANOMALY events"
            },
            summary.anomalies
        ));
    }
    report.verdict = if hard_error.is_some() && report.status.is_none() {
        Verdict::Error
    } else if report.warnings.is_empty() {
        Verdict::Ok
    } else {
        Verdict::Warn
    };
    report.message = hard_error;
    report.duration_ms = started.elapsed().as_millis();
    finish(&report, home);
    report
}

fn finish(report: &AuditReport, home: Option<&Path>) {
    let Some(home) = home else { return };
    let _ = save_report(home, report);
    if report.verdict != Verdict::Skip {
        let _ = learning::record_episode(
            home,
            "auditd",
            &format!(
                "auditd since={} events={} failed_logins={} anomalies={} warnings={}",
                report.since,
                report.summary.total,
                report.summary.failed_logins,
                report.summary.anomalies,
                report.warnings.len()
            ),
            "auditd:audit",
            report.verdict == Verdict::Ok,
            "auditd",
        );
    }
}

pub fn save_report(home: &Path, report: &AuditReport) -> Result<PathBuf, String> {
    let dir = home.join("tests");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("auditd-report-{ts}-{}.rdza", std::process::id()));
    let text = format!(
        "# zlom-ai auditd report {ts}\n{}\n",
        format_report(report, Lang::Pl)
    );
    learning::write_private(&path, &learning::redact_secrets(&text))?;
    learning::write_private(
        &dir.join("last.rdza"),
        &format!("{}\n", path.to_string_lossy()),
    )?;
    Ok(path)
}

pub fn format_report(report: &AuditReport, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = vec![format!(
        "[{}] auditd (--since {}): {} {}, {} {}, {:.1} s",
        report.verdict.code(),
        report.since,
        report.summary.total,
        if pl { "zdarzeń" } else { "events" },
        report.rules.len(),
        if pl { "reguł" } else { "rules" },
        report.duration_ms as f64 / 1000.0
    )];
    if let Some(status) = &report.status {
        lines.push(format!(
            "    enabled={} pid={} backlog={} lost={}",
            status
                .enabled
                .map(|v| v.to_string())
                .unwrap_or_else(|| "?".into()),
            status
                .pid
                .map(|v| v.to_string())
                .unwrap_or_else(|| "?".into()),
            status
                .backlog
                .map(|v| v.to_string())
                .unwrap_or_else(|| "?".into()),
            status
                .lost
                .map(|v| v.to_string())
                .unwrap_or_else(|| "?".into())
        ));
    }
    if !report.summary.by_type.is_empty() {
        let types: Vec<String> = report
            .summary
            .by_type
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        lines.push(format!("    {}", types.join(" ")));
    }
    if !report.summary.top_executables.is_empty() {
        let top: Vec<String> = report
            .summary
            .top_executables
            .iter()
            .map(|(k, v)| format!("{k}×{v}"))
            .collect();
        lines.push(format!(
            "    {}: {}",
            if pl {
                "top programy"
            } else {
                "top executables"
            },
            top.join(", ")
        ));
    }
    if !report.summary.top_users.is_empty() {
        let top: Vec<String> = report
            .summary
            .top_users
            .iter()
            .map(|(k, v)| format!("{k}×{v}"))
            .collect();
        lines.push(format!(
            "    {}: {}",
            if pl { "top użytkownicy" } else { "top users" },
            top.join(", ")
        ));
    }
    for warning in &report.warnings {
        lines.push(format!("    WARN: {warning}"));
    }
    if let Some(message) = &report.message {
        lines.push(format!("    {}", learning::redact_secrets(message)));
    }
    lines.join("\n")
}

pub fn report_json(report: &AuditReport) -> String {
    let by_type: Vec<String> = report
        .summary
        .by_type
        .iter()
        .map(|(k, v)| format!("\"{}\":{}", json_escape(k), v))
        .collect();
    let warnings: Vec<String> = report
        .warnings
        .iter()
        .map(|w| format!("\"{}\"", json_escape(&learning::redact_secrets(w))))
        .collect();
    let rules: Vec<String> = report
        .rules
        .iter()
        .map(|r| format!("\"{}\"", json_escape(r)))
        .collect();
    format!(
        "{{\"ok\":{},\"verdict\":\"{}\",\"exit_code\":{},\"since\":\"{}\",\"enabled\":{},\"pid\":{},\"backlog\":{},\"lost\":{},\"rules\":[{}],\"events\":{},\"by_type\":{{{}}},\"success\":{},\"failed\":{},\"failed_logins\":{},\"failed_auth\":{},\"anomalies\":{},\"exec_from_tmp\":{},\"sensitive_changes\":{},\"warnings\":[{}],\"duration_ms\":{},\"message\":{}}}",
        report.verdict == Verdict::Ok,
        report.verdict.code(),
        report.verdict.exit_code(),
        json_escape(&report.since),
        report
            .status
            .as_ref()
            .and_then(|s| s.enabled)
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into()),
        report
            .status
            .as_ref()
            .and_then(|s| s.pid)
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into()),
        report
            .status
            .as_ref()
            .and_then(|s| s.backlog)
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into()),
        report
            .status
            .as_ref()
            .and_then(|s| s.lost)
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into()),
        rules.join(","),
        report.summary.total,
        by_type.join(","),
        report.summary.success,
        report.summary.failed,
        report.summary.failed_logins,
        report.summary.failed_auth,
        report.summary.anomalies,
        report.summary.exec_from_tmp.len(),
        report.summary.sensitive_changes.len(),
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

/// Proponowane reguły audytu dla ekosystemu ZLOM jako argumenty
/// auditctl (tekst do przejrzenia; nic nie jest stosowane bez
/// `rules --apply`).
pub fn proposed_rules(repo_root: Option<&Path>) -> Vec<Vec<String>> {
    let repo = repo_root
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/storage/emulated/0/Hh/ZLOM-Rust-shell".into());
    let home = std::env::var("HOME").unwrap_or_else(|_| "~".into());
    let prefix_bin = std::env::var("PREFIX")
        .map(|p| format!("{p}/bin"))
        .unwrap_or_else(|_| "/usr/local/bin".into());
    let mut rules = vec![
        vec![
            "-w".into(),
            repo,
            "-p".into(),
            "wa".into(),
            "-k".into(),
            "zlom-repo".into(),
        ],
        vec![
            "-w".into(),
            format!("{home}/.zlom-ai"),
            "-p".into(),
            "wa".into(),
            "-k".into(),
            "zlom-ai-home".into(),
        ],
        vec![
            "-w".into(),
            "/etc/passwd".into(),
            "-p".into(),
            "wa".into(),
            "-k".into(),
            "identity".into(),
        ],
        vec![
            "-w".into(),
            "/etc/shadow".into(),
            "-p".into(),
            "wa".into(),
            "-k".into(),
            "identity".into(),
        ],
        vec![
            "-w".into(),
            "/etc/sudoers".into(),
            "-p".into(),
            "wa".into(),
            "-k".into(),
            "sudoers".into(),
        ],
    ];
    for binary in ["zlom", "cx80", "rdza", "cola", "zlom-ai"] {
        rules.push(vec![
            "-a".into(),
            "always,exit".into(),
            "-F".into(),
            "arch=b64".into(),
            "-S".into(),
            "execve".into(),
            "-F".into(),
            format!("exe={prefix_bin}/{binary}"),
            "-k".into(),
            format!("{binary}-exec"),
        ]);
    }
    rules
}

pub fn format_rules(rules: &[Vec<String>], lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = vec![if pl {
        "proponowane reguły audytu ZLOM (tylko tekst, nic nie zastosowano):".to_string()
    } else {
        "proposed ZLOM audit rules (text only, nothing applied):".to_string()
    }];
    for rule in rules {
        lines.push(format!("  auditctl {}", rule.join(" ")));
    }
    lines.push(if pl {
        "zastosowanie tylko świadomie: zlom-ai test auditd rules --apply (backup obecnych reguł do ~/.zlom-ai/audit-backups/, zwykle wymaga roota)".into()
    } else {
        "apply only explicitly: zlom-ai test auditd rules --apply (backs up current rules to ~/.zlom-ai/audit-backups/, usually needs root)".into()
    });
    lines.join("\n")
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApplyReport {
    pub backup: PathBuf,
    pub applied: usize,
    pub total: usize,
    pub error: Option<String>,
}

/// Zastosowanie reguł tylko po jawnym --apply: najpierw odczyt
/// obecnych reguł (brak uprawnień = jasny błąd, zero zmian),
/// backup do ~/.zlom-ai/audit-backups/, potem auditctl per reguła.
pub fn apply_rules(rules: &[Vec<String>], home: &Path, lang: Lang) -> Result<ApplyReport, String> {
    let pl = lang == Lang::Pl;
    let auditctl = find_auditctl().ok_or_else(|| install_hint(lang).to_string())?;
    let current = run_tool(&auditctl, &["-l"])?;
    let combined = format!("{}\n{}", current.stdout, current.stderr);
    if permission_denied(&combined) || !current.success {
        return Err(format!(
            "{}: {}",
            if pl {
                "nie mogę odczytać obecnych reguł (uprawnienia?) — nic nie zmieniam"
            } else {
                "cannot read current rules (permissions?) — changing nothing"
            },
            learning::redact_secrets(combined.trim())
        ));
    }
    let dir = home.join("audit-backups");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = dir.join(format!("rules-{ts}-{}.rdza", std::process::id()));
    learning::write_private(
        &backup,
        &format!(
            "# auditctl -l przed zastosowaniem reguł ZLOM\n{}",
            current.stdout
        ),
    )?;
    let mut applied = 0;
    let mut error = None;
    for rule in rules {
        let args: Vec<&str> = rule.iter().map(|s| s.as_str()).collect();
        match run_tool(&auditctl, &args) {
            Ok(output) if output.success => applied += 1,
            Ok(output) => {
                error = Some(learning::redact_secrets(
                    format!("{}\n{}", output.stdout, output.stderr).trim(),
                ));
                break;
            }
            Err(e) => {
                error = Some(e);
                break;
            }
        }
    }
    Ok(ApplyReport {
        backup,
        applied,
        total: rules.len(),
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_status_and_rules() {
        let status = parse_status(
            "enabled 1\nfailure 1\npid 1234\nrate_limit 0\nbacklog_limit 8192\nlost 3\nbacklog 7\n",
        );
        assert_eq!(status.enabled, Some(1));
        assert_eq!(status.pid, Some(1234));
        assert_eq!(status.lost, Some(3));
        assert_eq!(status.backlog, Some(7));
        assert!(parse_rules("No rules\n").is_empty());
        assert_eq!(parse_rules("-w /etc/passwd -p wa -k identity\n").len(), 1);
    }

    #[test]
    fn parse_ausearch_anomalies() {
        let text = "\
type=SYSCALL msg=audit(1.1:1): arch=c000003e syscall=59 success=yes exit=0 uid=1000 exe=\"/usr/bin/ls\" key=\"exec\"
type=EXECVE msg=audit(1.1:1): argc=2 a0=\"ls\" a1=\"--token=sekret123\"
type=SYSCALL msg=audit(1.1:2): arch=c000003e syscall=59 success=yes exit=0 uid=1000 exe=\"/tmp/zly\" key=\"exec\"
type=PATH msg=audit(1.1:3): item=0 name=\"/etc/passwd\" inode=1
type=USER_AUTH msg=audit(1.1:4): pid=1 uid=0 acct=\"armani\" res=failed
type=USER_LOGIN msg=audit(1.1:5): pid=1 uid=0 acct=\"armani\" res=failed
type=ANOMALY msg=audit(1.1:6): auid=1000
";
        let summary = parse_ausearch(text);
        assert_eq!(summary.total, 7);
        assert_eq!(summary.failed_logins, 1);
        assert_eq!(summary.failed_auth, 1);
        assert_eq!(summary.anomalies, 1);
        assert_eq!(summary.exec_from_tmp, vec!["/tmp/zly".to_string()]);
        assert_eq!(summary.sensitive_changes, vec!["/etc/passwd".to_string()]);
        assert!(summary
            .top_executables
            .iter()
            .any(|(name, count)| name == "ls" && *count == 1));
        // Sekret z argv nie ląduje w podsumowaniu.
        let debug = format!("{summary:?}");
        assert!(!debug.contains("sekret123"), "{debug}");
    }

    #[test]
    fn parse_aureport_summary_counts() {
        let mut summary = EventSummary::default();
        parse_aureport_summary(
            "Summary Report\nNumber of failed logins: 4\nNumber of failed authentications: 2\nNumber of anomaly events: 1\n",
            &mut summary,
        );
        assert_eq!(summary.failed_logins, 4);
        assert_eq!(summary.failed_auth, 2);
        assert_eq!(summary.anomalies, 1);
    }

    #[test]
    fn proposed_rules_cover_ecosystem() {
        let rules = proposed_rules(Some(Path::new("/repo")));
        let text = format_rules(&rules, Lang::Pl);
        assert!(text.contains("zlom-repo"), "{text}");
        assert!(text.contains("cx80-exec"), "{text}");
        assert!(text.contains("/etc/shadow"), "{text}");
        assert!(text.contains("--apply"), "{text}");
    }
}
