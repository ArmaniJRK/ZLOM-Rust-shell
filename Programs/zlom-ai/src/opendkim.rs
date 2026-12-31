//! OpenDKIM w aplikacji testującej zlom-ai: podpisywanie
//! i weryfikacja poczty DKIM (milter), konfiguracja i format
//! nagłówka — domyślnie offline, zero DNS.
//!
//! Uwaga nazewnicza: Armani napisał „OpenDKM”; rozumiemy to jako
//! OpenDKIM, bo narzędzie bezpieczeństwa o nazwie OpenDKM nie
//! występuje. Założenie jest zapisane w README, żeby mógł
//! sprostować.
//!
//! Zasady: tylko odczyt; treści kluczy prywatnych NIGDY nie są
//! czytane do raportu/logów (tylko metadane: istnieje, prawa);
//! rekord DNS selektora sprawdza wyłącznie jawne `--dns`
//! (świadoma zgoda na sieć w tej jednej komendzie); proponowana
//! konfiguracja to dry-run, `--apply` z backupem, klucze nie są
//! generowane automatycznie, usługi nie są restartowane.
//! Pełna weryfikacja DKIM wymaga klucza publicznego z DNS
//! i poprawnej kanonizacji MTA — moduł sprawdza konfigurację
//! i format nagłówka, nie zastępuje testu wysyłki poczty.
//!
//! Kody wyjścia: OK=0, WARN=1, ERROR=2, SKIP=3.

use crate::config::Lang;
use crate::learning;
use crate::ollama::json_escape;
use crate::tester::{self, CmdSpec};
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

#[derive(Debug, Clone, PartialEq)]
pub struct KeyFileInfo {
    pub path: String,
    pub exists: bool,
    pub mode: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigInfo {
    pub exists: bool,
    pub path: Option<PathBuf>,
    pub mode: Option<String>,
    pub socket: Option<String>,
    pub domain: Option<String>,
    pub selector: Option<String>,
    pub key_table: Option<String>,
    pub signing_table: Option<String>,
    pub trusted_hosts: Option<String>,
    pub canonicalization: Option<String>,
    pub table_domains: Vec<String>,
    pub table_selectors: Vec<String>,
    pub key_files: Vec<KeyFileInfo>,
    pub parse_errors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignatureInfo {
    pub present: bool,
    pub domain: Option<String>,
    pub selector: Option<String>,
    pub algorithm: Option<String>,
    pub canonicalization: Option<String>,
    pub has_body_hash: bool,
    pub has_signature: bool,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DkimReport {
    pub verdict: Verdict,
    pub binary: Option<PathBuf>,
    pub version: Option<String>,
    pub config: ConfigInfo,
    pub signature: Option<SignatureInfo>,
    pub service_active: Option<bool>,
    pub dns_checked: bool,
    pub dns_ok: Option<bool>,
    pub warnings: Vec<String>,
    pub duration_ms: u128,
    pub message: Option<String>,
}

pub fn install_hint(lang: Lang) -> &'static str {
    match lang {
        Lang::Pl => "OpenDKIM niedostępny — Debian: apt install opendkim opendkim-tools; Termux/Android: zwykle niedostępny, moduł SKIP (zał.: „OpenDKM” = OpenDKIM)",
        Lang::En => "OpenDKIM not available — Debian: apt install opendkim opendkim-tools; Termux/Android: usually unavailable, module SKIP (assumption: \"OpenDKM\" = OpenDKIM)",
    }
}

fn find_tool(env_name: &str, name: &str) -> Option<PathBuf> {
    if let Ok(path) = std::env::var(env_name) {
        let path = PathBuf::from(path);
        return if std::fs::metadata(&path)
            .map(|m| m.is_file())
            .unwrap_or(false)
        {
            Some(path)
        } else {
            None
        };
    }
    tester::find_program(name)
}

pub fn find_opendkim() -> Option<PathBuf> {
    find_tool("ZLOM_AI_OPENDKIM", "opendkim")
}

pub fn find_testkey() -> Option<PathBuf> {
    find_tool("ZLOM_AI_OPENDKIM_TESTKEY", "opendkim-testkey")
}

/// Parser opendkim.conf: linie `Klucz Wartość`, komentarze `#`.
/// Tabele (KeyTable/SigningTable/TrustedHosts) czytane tylko
/// po wpisy domen/selektorów i ścieżki kluczy (metadane);
/// treści kluczy prywatnych nigdy nie są otwierane.
pub fn parse_config_text(text: &str) -> ConfigInfo {
    let mut info = ConfigInfo {
        exists: true,
        ..Default::default()
    };
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or("");
        let value = parts.next().map(|v| v.trim()).unwrap_or("");
        if value.is_empty() {
            info.parse_errors
                .push(format!("linia {}: {key} bez wartości", index + 1));
            continue;
        }
        match key {
            "Mode" => info.mode = Some(value.to_string()),
            "Socket" => info.socket = Some(value.to_string()),
            "Domain" => info.domain = Some(value.to_string()),
            "Selector" => info.selector = Some(value.to_string()),
            "KeyTable" => info.key_table = Some(strip_refile(value)),
            "SigningTable" => info.signing_table = Some(strip_refile(value)),
            "TrustedHosts" => info.trusted_hosts = Some(strip_refile(value)),
            "Canonicalization" => info.canonicalization = Some(value.to_string()),
            _ => {}
        }
    }
    if let Some(mode) = &info.mode {
        if !["s", "v", "sv", "vs"].contains(&mode.as_str()) {
            info.parse_errors
                .push(format!("Mode {mode:?}: oczekiwane s, v albo sv"));
        }
    }
    info
}

fn strip_refile(value: &str) -> String {
    value
        .strip_prefix("refile:")
        .or_else(|| value.strip_prefix("file:"))
        .unwrap_or(value)
        .to_string()
}

fn key_file_info(path: &Path) -> KeyFileInfo {
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let mode = None;
    KeyFileInfo {
        path: path.to_string_lossy().into_owned(),
        exists: path.is_file(),
        mode,
    }
}

/// Wczytuje config z pliku i dokłada wpisy tabel + metadane
/// kluczy. Ścieżki względne tabel rozwiązywane względem
/// katalogu configu.
pub fn load_config(path: &Path) -> ConfigInfo {
    let Ok(text) = std::fs::read_to_string(path) else {
        return ConfigInfo {
            path: Some(path.to_path_buf()),
            ..Default::default()
        };
    };
    let mut info = parse_config_text(&text);
    info.path = Some(path.to_path_buf());
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let resolve = |value: &str| -> PathBuf {
        let candidate = PathBuf::from(value);
        if candidate.is_absolute() {
            candidate
        } else {
            base.join(candidate)
        }
    };
    if let Some(key_table) = info.key_table.clone() {
        if let Ok(table) = std::fs::read_to_string(resolve(&key_table)) {
            for line in table.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                // nazwa domena:selektor:/ścieżka/klucza
                if let Some((_, rest)) = line.split_once(char::is_whitespace) {
                    let fields: Vec<&str> = rest.trim().split(':').collect();
                    if fields.len() >= 3 {
                        if !info.table_domains.contains(&fields[0].to_string()) {
                            info.table_domains.push(fields[0].to_string());
                        }
                        if !info.table_selectors.contains(&fields[1].to_string()) {
                            info.table_selectors.push(fields[1].to_string());
                        }
                        info.key_files
                            .push(key_file_info(&resolve(&fields[2..].join(":"))));
                    }
                }
            }
        }
    }
    if let Some(signing_table) = info.signing_table.clone() {
        if let Ok(table) = std::fs::read_to_string(resolve(&signing_table)) {
            for line in table.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((pattern, _)) = line.split_once(char::is_whitespace) {
                    let domain = pattern.rsplit('@').next().unwrap_or(pattern);
                    if !domain.is_empty() && !info.table_domains.contains(&domain.to_string()) {
                        info.table_domains.push(domain.to_string());
                    }
                }
            }
        }
    }
    if info.domain.is_none() {
        info.domain = info.table_domains.first().cloned();
    }
    if info.selector.is_none() {
        info.selector = info.table_selectors.first().cloned();
    }
    info
}

/// Parser nagłówka DKIM-Signature z wiadomości .eml: tagi
/// d=/s=/a=/c=/bh=/b=, format bez weryfikacji kryptograficznej
/// (ta wymaga klucza publicznego z DNS).
pub fn parse_message_signature(text: &str) -> SignatureInfo {
    let mut info = SignatureInfo::default();
    // Rozwiń zawinięte nagłówki (kontynuacja od spacji/taba).
    let mut headers: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.is_empty() {
            break;
        }
        if (line.starts_with(' ') || line.starts_with('\t')) && !headers.is_empty() {
            let last = headers.len() - 1;
            headers[last].push(' ');
            headers[last].push_str(line.trim());
        } else {
            headers.push(line.to_string());
        }
    }
    let Some(header) = headers
        .iter()
        .find(|h| h.to_lowercase().starts_with("dkim-signature:"))
    else {
        info.problems.push("brak nagłówka DKIM-Signature".into());
        return info;
    };
    info.present = true;
    let value = header.split_once(':').map(|(_, v)| v).unwrap_or("");
    for tag in value.split(';') {
        let tag = tag.trim();
        let Some((name, tag_value)) = tag.split_once('=') else {
            continue;
        };
        let tag_value = tag_value.trim().replace(char::is_whitespace, "");
        match name.trim() {
            "d" => info.domain = Some(tag_value),
            "s" => info.selector = Some(tag_value),
            "a" => info.algorithm = Some(tag_value),
            "c" => info.canonicalization = Some(tag_value),
            "bh" => info.has_body_hash = is_base64ish(&tag_value),
            "b" => info.has_signature = is_base64ish(&tag_value),
            _ => {}
        }
    }
    if info.domain.as_deref().unwrap_or("").is_empty() {
        info.problems.push("DKIM-Signature bez d= (domena)".into());
    }
    if info.selector.as_deref().unwrap_or("").is_empty() {
        info.problems
            .push("DKIM-Signature bez s= (selektor)".into());
    }
    match info.algorithm.as_deref() {
        Some("rsa-sha256") | Some("ed25519-sha256") => {}
        Some(other) => info
            .problems
            .push(format!("nietypowy algorytm DKIM a={other}")),
        None => info
            .problems
            .push("DKIM-Signature bez a= (algorytm)".into()),
    }
    if !info.has_body_hash {
        info.problems
            .push("brak/niepoprawny bh= (hash treści)".into());
    }
    if !info.has_signature {
        info.problems.push("brak/niepoprawny b= (podpis)".into());
    }
    info
}

fn is_base64ish(value: &str) -> bool {
    value.len() >= 8
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
}

fn run_tool(program: &Path, args: &[&str]) -> Result<tester::CmdOutput, String> {
    tester::run_spec(&CmdSpec {
        program: program.to_string_lossy().into_owned(),
        args: args.iter().map(|a| a.to_string()).collect(),
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        envs: tester::offline_envs(),
    })
}

/// Audyt OpenDKIM tylko-do-odczytu. `dns` = jawna zgoda na
/// sprawdzenie rekordu DNS przez opendkim-testkey (jedyna sieć).
pub fn audit(
    config_override: Option<&Path>,
    message: Option<&Path>,
    dns: bool,
    home: Option<&Path>,
    lang: Lang,
) -> DkimReport {
    let started = Instant::now();
    let pl = lang == Lang::Pl;
    let binary = find_opendkim();
    let config_path = config_override
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("/etc/opendkim.conf"));
    let mut report = DkimReport {
        verdict: Verdict::Skip,
        binary: binary.clone(),
        version: None,
        config: load_config(&config_path),
        signature: None,
        service_active: None,
        dns_checked: false,
        dns_ok: None,
        warnings: Vec::new(),
        duration_ms: 0,
        message: None,
    };
    if binary.is_none() && !report.config.exists && message.is_none() {
        report.message = Some(install_hint(lang).to_string());
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    }
    if let Some(binary_path) = &binary {
        if let Ok(output) = run_tool(binary_path, &["-V"]) {
            let first = output
                .stdout
                .lines()
                .chain(output.stderr.lines())
                .find(|l| !l.trim().is_empty())
                .map(|l| learning::redact_secrets(l.trim()));
            report.version = first;
        }
        // Status usługi tylko odczyt, gdy systemctl dostępny
        // i config domyślny (nie fixture z --config).
        if config_override.is_none() {
            if let Some(systemctl) = find_tool("ZLOM_AI_SYSTEMCTL", "systemctl") {
                if let Ok(output) = run_tool(&systemctl, &["status", "opendkim", "--no-pager"]) {
                    let combined = format!("{}\n{}", output.stdout, output.stderr);
                    if combined.contains("Active: active") {
                        report.service_active = Some(true);
                    } else if combined.contains("Active: inactive")
                        || combined.contains("Active: failed")
                    {
                        report.service_active = Some(false);
                    }
                }
            }
        }
    }
    // Ostrzeżenia konfiguracji.
    let config = &report.config;
    for error in &config.parse_errors {
        report.warnings.push(error.clone());
    }
    match config.mode.as_deref() {
        Some("v") => report.warnings.push(if pl {
            "Mode v: tylko weryfikacja, bez podpisywania (rozważ sv)".into()
        } else {
            "Mode v: verify only, no signing (consider sv)".into()
        }),
        Some("s") => report.warnings.push(if pl {
            "Mode s: tylko podpisywanie, bez weryfikacji (rozważ sv)".into()
        } else {
            "Mode s: sign only, no verification (consider sv)".into()
        }),
        None if config.exists => report.warnings.push(if pl {
            "brak Mode w konfiguracji (domyślnie sv, ale jawne lepsze)".into()
        } else {
            "no Mode in config (default sv, but explicit is better)".into()
        }),
        _ => {}
    }
    if config.exists && config.socket.is_none() {
        report.warnings.push(if pl {
            "brak Socket w konfiguracji (milter nie ma jak rozmawiać z MTA)".into()
        } else {
            "no Socket in config (the milter cannot talk to the MTA)".into()
        });
    }
    for (label, table) in [
        ("KeyTable", &config.key_table),
        ("SigningTable", &config.signing_table),
        ("TrustedHosts", &config.trusted_hosts),
    ] {
        if let Some(table) = table {
            let base = config_path.parent().unwrap_or_else(|| Path::new("."));
            let candidate = PathBuf::from(table);
            let resolved = if candidate.is_absolute() {
                candidate
            } else {
                base.join(candidate)
            };
            if !resolved.is_file() {
                report
                    .warnings
                    .push(format!("{label}: brak pliku {}", resolved.display()));
            }
        }
    }
    for key in &config.key_files {
        if !key.exists {
            report
                .warnings
                .push(format!("klucz prywatny nie istnieje: {}", key.path));
        } else if let Some(mode) = key.mode {
            if mode & 0o027 != 0 {
                report.warnings.push(format!(
                    "klucz prywatny {} ma prawa {mode:04o} (oczekiwane 0600/0640, właściciel opendkim)",
                    key.path
                ));
            }
        }
    }
    if report.service_active == Some(false) {
        report.warnings.push(if pl {
            "usługa opendkim nieaktywna (systemctl status)".into()
        } else {
            "opendkim service inactive (systemctl status)".into()
        });
    }
    // Nagłówek wiadomości.
    if let Some(message_path) = message {
        match std::fs::read_to_string(message_path) {
            Ok(text) => {
                let signature = parse_message_signature(&text);
                for problem in &signature.problems {
                    report.warnings.push(problem.clone());
                }
                report.signature = Some(signature);
            }
            Err(e) => {
                report.verdict = Verdict::Error;
                report.message = Some(format!("{}: {e}", message_path.display()));
                report.duration_ms = started.elapsed().as_millis();
                finish(&report, home);
                return report;
            }
        }
    }
    // DNS tylko za jawnym --dns.
    if dns {
        report.dns_checked = true;
        let domain = report
            .signature
            .as_ref()
            .and_then(|s| s.domain.clone())
            .or_else(|| report.config.domain.clone());
        let selector = report
            .signature
            .as_ref()
            .and_then(|s| s.selector.clone())
            .or_else(|| report.config.selector.clone());
        match (find_testkey(), domain, selector) {
            (Some(testkey), Some(domain), Some(selector)) => {
                match run_tool(&testkey, &["-d", &domain, "-s", &selector, "-vvv"]) {
                    Ok(output) => {
                        let combined = format!("{}\n{}", output.stdout, output.stderr);
                        let ok = output.success || combined.to_lowercase().contains("key ok");
                        report.dns_ok = Some(ok);
                        if !ok {
                            report.warnings.push(format!(
                                "opendkim-testkey: rekord DNS {selector}._domainkey.{domain} nie przeszedł: {}",
                                learning::redact_secrets(combined.trim())
                            ));
                        }
                    }
                    Err(e) => {
                        report.dns_ok = Some(false);
                        report.warnings.push(e);
                    }
                }
            }
            _ => {
                report.dns_ok = Some(false);
                report.warnings.push(if pl {
                    "--dns: brak opendkim-testkey albo domeny/selektora — rekordu nie sprawdzono"
                        .into()
                } else {
                    "--dns: no opendkim-testkey or domain/selector — record not checked".into()
                });
            }
        }
    }
    report.verdict = if report.warnings.is_empty() {
        Verdict::Ok
    } else {
        Verdict::Warn
    };
    report.duration_ms = started.elapsed().as_millis();
    finish(&report, home);
    report
}

fn finish(report: &DkimReport, home: Option<&Path>) {
    let Some(home) = home else { return };
    let _ = save_report(home, report);
    if report.verdict != Verdict::Skip {
        let _ = learning::record_episode(
            home,
            "opendkim",
            &format!(
                "opendkim mode={} warnings={} dns_checked={}",
                report.config.mode.as_deref().unwrap_or("-"),
                report.warnings.len(),
                report.dns_checked
            ),
            "opendkim:audit",
            report.verdict == Verdict::Ok,
            "opendkim",
        );
    }
}

pub fn save_report(home: &Path, report: &DkimReport) -> Result<PathBuf, String> {
    let dir = home.join("tests");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("opendkim-report-{ts}-{}.rdza", std::process::id()));
    let text = format!(
        "# zlom-ai opendkim report {ts}\n{}\n",
        format_report(report, Lang::Pl)
    );
    learning::write_private(&path, &learning::redact_secrets(&text))?;
    learning::write_private(
        &dir.join("last.rdza"),
        &format!("{}\n", path.to_string_lossy()),
    )?;
    Ok(path)
}

pub fn format_report(report: &DkimReport, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let config = &report.config;
    let mut lines = vec![format!(
        "[{}] OpenDKIM: Mode={} Domain={} Selector={} {:.1} s",
        report.verdict.code(),
        config.mode.as_deref().unwrap_or("-"),
        config.domain.as_deref().unwrap_or("-"),
        config.selector.as_deref().unwrap_or("-"),
        report.duration_ms as f64 / 1000.0
    )];
    if let Some(version) = &report.version {
        lines.push(format!("    {version}"));
    }
    if let Some(socket) = &config.socket {
        lines.push(format!("    Socket: {socket}"));
    }
    for key in &config.key_files {
        lines.push(format!(
            "    {}: {} {}",
            if pl { "klucz" } else { "key" },
            key.path,
            match (key.exists, key.mode) {
                (true, Some(mode)) => format!("({mode:04o}, treści nie czytałem)"),
                (true, None) => "(istnieje, treści nie czytałem)".into(),
                _ => "(brak)".into(),
            }
        ));
    }
    if let Some(signature) = &report.signature {
        lines.push(format!(
            "    DKIM-Signature: d={} s={} a={} bh={} b={} ({})",
            signature.domain.as_deref().unwrap_or("-"),
            signature.selector.as_deref().unwrap_or("-"),
            signature.algorithm.as_deref().unwrap_or("-"),
            if signature.has_body_hash {
                "ok"
            } else {
                "brak"
            },
            if signature.has_signature {
                "ok"
            } else {
                "brak"
            },
            if pl {
                "format offline; weryfikacja kryptograficzna wymaga DNS"
            } else {
                "offline format; cryptographic verification needs DNS"
            }
        ));
    }
    if report.dns_checked {
        lines.push(format!(
            "    DNS (--dns): {}",
            match report.dns_ok {
                Some(true) => "rekord selektora OK",
                Some(false) => "rekord selektora NIE przeszedł",
                None => "nie sprawdzono",
            }
        ));
    }
    for warning in &report.warnings {
        lines.push(format!("    WARN: {}", learning::redact_secrets(warning)));
    }
    if let Some(message) = &report.message {
        lines.push(format!("    {}", learning::redact_secrets(message)));
    }
    lines.join("\n")
}

pub fn report_json(report: &DkimReport) -> String {
    let warnings: Vec<String> = report
        .warnings
        .iter()
        .map(|w| format!("\"{}\"", json_escape(&learning::redact_secrets(w))))
        .collect();
    let key_files: Vec<String> = report
        .config
        .key_files
        .iter()
        .map(|k| {
            format!(
                "{{\"path\":\"{}\",\"exists\":{},\"mode\":{}}}",
                json_escape(&k.path),
                k.exists,
                k.mode
                    .map(|m| format!("\"{m:04o}\""))
                    .unwrap_or_else(|| "null".into())
            )
        })
        .collect();
    format!(
        "{{\"ok\":{},\"verdict\":\"{}\",\"exit_code\":{},\"mode\":{},\"domain\":{},\"selector\":{},\"socket\":{},\"key_files\":[{}],\"signature_present\":{},\"dns_checked\":{},\"dns_ok\":{},\"service_active\":{},\"warnings\":[{}],\"duration_ms\":{},\"message\":{}}}",
        report.verdict == Verdict::Ok,
        report.verdict.code(),
        report.verdict.exit_code(),
        report
            .config
            .mode
            .as_ref()
            .map(|m| format!("\"{}\"", json_escape(m)))
            .unwrap_or_else(|| "null".into()),
        report
            .config
            .domain
            .as_ref()
            .map(|m| format!("\"{}\"", json_escape(m)))
            .unwrap_or_else(|| "null".into()),
        report
            .config
            .selector
            .as_ref()
            .map(|m| format!("\"{}\"", json_escape(m)))
            .unwrap_or_else(|| "null".into()),
        report
            .config
            .socket
            .as_ref()
            .map(|m| format!("\"{}\"", json_escape(m)))
            .unwrap_or_else(|| "null".into()),
        key_files.join(","),
        report
            .signature
            .as_ref()
            .map(|s| s.present)
            .unwrap_or(false),
        report.dns_checked,
        report
            .dns_ok
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into()),
        report
            .service_active
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into()),
        warnings.join(","),
        report.duration_ms,
        report
            .message
            .as_ref()
            .map(|m| format!("\"{}\"", json_escape(&learning::redact_secrets(m))))
            .unwrap_or_else(|| "null".into())
    )
}

// ---------------------------------------------------------------- proponowana konfiguracja

pub fn proposed_config() -> String {
    "\
# Proponowana konfiguracja OpenDKIM (zlom-ai, dry-run do przejrzenia)
# Założenie: „OpenDKM” = OpenDKIM (podpisywanie/weryfikacja DKIM).
Syslog yes
UMask 002
Mode sv
Canonicalization relaxed/relaxed
Socket local:/run/opendkim/opendkim.sock
PidFile /run/opendkim/opendkim.pid
KeyTable refile:/etc/opendkim/key.table
SigningTable refile:/etc/opendkim/signing.table
TrustedHosts refile:/etc/opendkim/trusted.hosts
# Klucza NIE generuję automatycznie. Ręcznie, świadomie:
#   opendkim-genkey -b 2048 -d TWOJA-DOMENA -s mail -D /etc/opendkim/keys/TWOJA-DOMENA
# potem rekord DNS TXT mail._domainkey.TWOJA-DOMENA z mail.txt,
# prawa klucza prywatnego 0600/0640 i właściciel opendkim.
# Obok DKIM ustaw też SPF i DMARC w DNS domeny.
"
    .to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApplyReport {
    pub backup: PathBuf,
    pub target: PathBuf,
    pub genkey_hint: String,
}

/// Zapis proponowanej konfiguracji tylko po --apply, z backupem
/// do ~/.zlom-ai/opendkim-backups/. Kluczy nie generuje, usługi
/// nie restartuje.
pub fn apply_config(target: &Path, home: &Path, lang: Lang) -> Result<ApplyReport, String> {
    let dir = home.join("opendkim-backups");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = dir.join(format!("opendkim.conf-{ts}-{}.bak", std::process::id()));
    let existing = std::fs::read_to_string(target).unwrap_or_default();
    learning::write_private(&backup, &existing)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(target, proposed_config()).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(ApplyReport {
        backup,
        target: target.to_path_buf(),
        genkey_hint: match lang {
            Lang::Pl => "klucz wygeneruj ręcznie: opendkim-genkey -b 2048 -d TWOJA-DOMENA -s mail -D /etc/opendkim/keys/TWOJA-DOMENA; restart usługi też ręcznie".into(),
            Lang::En => "generate the key manually: opendkim-genkey -b 2048 -d YOUR-DOMAIN -s mail -D /etc/opendkim/keys/YOUR-DOMAIN; restart the service manually too".into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_config_mode_socket_tables() {
        let info = parse_config_text(
            "# komentarz\nMode sv\nSocket local:/run/opendkim/opendkim.sock\nDomain example.invalid\nSelector mail\nKeyTable refile:/etc/opendkim/key.table\nSigningTable refile:/etc/opendkim/signing.table\nTrustedHosts refile:/etc/opendkim/trusted.hosts\nCanonicalization relaxed/relaxed\n",
        );
        assert_eq!(info.mode.as_deref(), Some("sv"));
        assert_eq!(info.domain.as_deref(), Some("example.invalid"));
        assert_eq!(info.selector.as_deref(), Some("mail"));
        assert_eq!(info.key_table.as_deref(), Some("/etc/opendkim/key.table"));
        assert!(info.parse_errors.is_empty(), "{info:?}");
        let bad = parse_config_text("Mode x\nSocket\n");
        assert_eq!(bad.parse_errors.len(), 2, "{bad:?}");
    }

    #[test]
    fn parse_dkim_signature_header() {
        let message = "From: a@example.invalid\nDKIM-Signature: v=1; a=rsa-sha256; c=relaxed/relaxed;\n d=example.invalid; s=mail; h=from:to:subject;\n bh=47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=;\n b=AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcd=\nSubject: test\n\ntresc\n";
        let info = parse_message_signature(message);
        assert!(info.present);
        assert_eq!(info.domain.as_deref(), Some("example.invalid"));
        assert_eq!(info.selector.as_deref(), Some("mail"));
        assert!(info.has_body_hash && info.has_signature);
        assert!(info.problems.is_empty(), "{info:?}");
        let missing = parse_message_signature("From: a@b\n\nx\n");
        assert!(!missing.present);
    }

    #[test]
    fn key_permissions_metadata_only() {
        let dir = std::env::temp_dir().join(format!("zlom-ai-dkim-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = dir.join("mail.private");
        std::fs::write(&key, "SEKRET-KLUCZA").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let info = key_file_info(&key);
        assert!(info.exists);
        #[cfg(unix)]
        assert_eq!(info.mode, Some(0o600));
        assert!(!format!("{info:?}").contains("SEKRET-KLUCZA"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
