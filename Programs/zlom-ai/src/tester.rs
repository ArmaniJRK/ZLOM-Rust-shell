//! Moduły i aplikacje testowe zlom-ai: testy offline ekosystemu
//! ZLOM i dowolnych projektów Rust/COLA.
//!
//! Offline jest wymuszone: komendy testowe dostają
//! `CARGO_NET_OFFLINE=true` i `--offline`, zmienne proxy są
//! usuwane ze środowiska dziecka, ollama nie bierze udziału.
//! Wyniki są parsowane (passed/failed/ignored, nazwy padniętych
//! testów, pierwsze linie błędów), zapisywane jako raport
//! w `~/.zlom-ai/tests/` (0600/0700) i zasilają samonaukę.

use crate::auditd;
use crate::clamav;
use crate::config::Lang;
use crate::fixer;
use crate::learning;
use crate::meth;
use crate::mould_core;
use crate::ollama::json_escape;
use crate::opendkim;
use crate::wazuh;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModuleKind {
    /// Projekt Rust/COLA testowany cargo/cola test --offline.
    Project,
    /// Skan ClamAV całego repo (SKIP bez clamscan).
    Clamav,
    /// Audyt Linux Audit (SKIP bez narzędzi/uprawnień).
    Auditd,
    /// Wazuh lokalnie offline (SKIP bez instalacji).
    Wazuh,
    /// OpenDKIM: config/nagłówek DKIM offline (SKIP bez instalacji).
    Opendkim,
    /// Meth: metadata binarek ELF/PE/APK, heurystyki offline.
    Meth,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModuleInfo {
    pub name: &'static str,
    pub dir: &'static str,
    pub desc_pl: &'static str,
    pub desc_en: &'static str,
    pub kind: ModuleKind,
}

const MODULES: &[ModuleInfo] = &[
    ModuleInfo {
        name: "zlom",
        dir: "Programs/zlom",
        desc_pl: "powłoka ZLOM",
        desc_en: "ZLOM shell",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "rdza-cola",
        dir: "Programs/rdza",
        desc_pl: "RDZA + COLA (osobne programy, jeden crate)",
        desc_en: "RDZA + COLA (separate programs, one crate)",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "mould",
        dir: "Programs/mould",
        desc_pl: "język MOULD (mouldc)",
        desc_en: "MOULD language (mouldc)",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "translations",
        dir: "Translations",
        desc_pl: "Translations + 56 programów język2język",
        desc_en: "Translations + 56 language2language programs",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "swapsrv",
        dir: "Programs/swapsrv",
        desc_pl: "serwer modułów SWAPSRV",
        desc_en: "SWAPSRV module server",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "cx80",
        dir: "Programs/cx80",
        desc_pl: "CX80 język x8",
        desc_en: "CX80 x8 language",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "zlom-edit",
        dir: "Programs/zlom-edit",
        desc_pl: "edytor TUI",
        desc_en: "TUI editor",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "zlom-proc",
        dir: "Programs/zlom-proc",
        desc_pl: "menedżer procesów",
        desc_en: "process manager",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "zlom-db",
        dir: "Programs/zlom-db",
        desc_pl: "lokalna baza",
        desc_en: "local database",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "zlom-dev",
        dir: "Programs/zlom-dev",
        desc_pl: "centrum deweloperskie",
        desc_en: "developer centre",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "zlom-ai",
        dir: "Programs/zlom-ai",
        desc_pl: "ten asystent",
        desc_en: "this assistant",
        kind: ModuleKind::Project,
    },
    ModuleInfo {
        name: "clamav",
        dir: ".",
        desc_pl: "antywirus ClamAV: skan repo offline (SKIP bez clamscan)",
        desc_en: "ClamAV antivirus: offline repo scan (SKIP without clamscan)",
        kind: ModuleKind::Clamav,
    },
    ModuleInfo {
        name: "auditd",
        dir: ".",
        desc_pl: "Linux Audit: status/reguły/zdarzenia (SKIP bez narzędzi/roota)",
        desc_en: "Linux Audit: status/rules/events (SKIP without tools/root)",
        kind: ModuleKind::Auditd,
    },
    ModuleInfo {
        name: "wazuh",
        dir: ".",
        desc_pl: "Wazuh SIEM/XDR lokalnie offline: status/alerty (SKIP bez instalacji)",
        desc_en: "Wazuh SIEM/XDR local offline: status/alerts (SKIP without installation)",
        kind: ModuleKind::Wazuh,
    },
    ModuleInfo {
        name: "opendkim",
        dir: ".",
        desc_pl: "OpenDKIM: podpisywanie/weryfikacja DKIM, config offline (SKIP bez instalacji)",
        desc_en: "OpenDKIM: DKIM signing/verification, offline config (SKIP without installation)",
        kind: ModuleKind::Opendkim,
    },
    ModuleInfo {
        name: "meth",
        dir: ".",
        desc_pl: "meth: metadata binarek ekosystemu ELF/PE/APK, entropia/sekcje/hardening (heurystyki, bez sygnatur payloadów)",
        desc_en: "meth: ecosystem binary metadata ELF/PE/APK, entropy/sections/hardening (heuristics, no payload signatures)",
        kind: ModuleKind::Meth,
    },
    ModuleInfo {
        name: "zlom-usb",
        dir: "Programs/zlom-usb",
        desc_pl: "urządzenia USB",
        desc_en: "USB devices",
        kind: ModuleKind::Project,
    },
];

pub fn modules() -> &'static [ModuleInfo] {
    MODULES
}

pub fn module_by_name(name: &str) -> Option<&'static ModuleInfo> {
    MODULES.iter().find(|m| m.name == name)
}

/// Korzeń repo: katalog z Programs/zlom-ai i Translations,
/// szukany w górę od `start`.
pub fn find_repo_root(start: &Path) -> Option<PathBuf> {
    let mut dir = if start.is_file() {
        start.parent()?.to_path_buf()
    } else {
        start.to_path_buf()
    };
    loop {
        if dir.join("Programs/zlom-ai").is_dir() && dir.join("Translations").is_dir() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

pub fn find_program(name: &str) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    // Termux / cache buildów RDZA, gdzie lądują binarki ekosystemu.
    let mut candidates = Vec::new();
    if let Ok(prefix) = std::env::var("PREFIX") {
        candidates.push(PathBuf::from(prefix).join("bin").join(name));
    }
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(
            PathBuf::from(&home)
                .join(".cache/rdza-target/release")
                .join(name),
        );
        candidates.push(PathBuf::from(home).join(".local/bin").join(name));
    }
    candidates.into_iter().find(|p| is_executable(p))
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Specyfikacja komendy offline: program, argumenty, katalog
/// i środowisko wymuszające brak sieci.
#[derive(Debug, Clone, PartialEq)]
pub struct CmdSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub envs: Vec<(String, String)>,
}

impl CmdSpec {
    pub fn display(&self) -> String {
        let mut out = self.program.clone();
        for arg in &self.args {
            out.push(' ');
            out.push_str(arg);
        }
        out
    }
}

pub fn offline_envs() -> Vec<(String, String)> {
    vec![
        ("CARGO_NET_OFFLINE".into(), "true".into()),
        ("CARGO_TERM_COLOR".into(), "never".into()),
        ("ZLOM_AI_OFFLINE".into(), "1".into()),
    ]
}

/// Wybór komendy testowej projektu: COLA, gdy jest dostępna
/// i projekt ma Cargo.rdza/Cola.rdza (builder ekosystemu, bez
/// cargo); inaczej cargo test --offline. Sam Cola.rdza bez coli
/// to jasny błąd, nie ciche przejście na sieć.
pub fn test_command(dir: &Path) -> Result<CmdSpec, String> {
    let has_cargo_toml = dir.join("Cargo.toml").is_file();
    let has_cargo_rdza = dir.join("Cargo.rdza").is_file();
    let has_cola_rdza = dir.join("Cola.rdza").is_file();
    if !has_cargo_toml && !has_cargo_rdza && !has_cola_rdza {
        return Err(format!(
            "{}: brak Cargo.toml/Cargo.rdza/Cola.rdza — nie wiem, jak testować",
            dir.display()
        ));
    }
    if (has_cargo_rdza || has_cola_rdza) && find_program("cola").is_some() {
        return Ok(CmdSpec {
            program: "cola".into(),
            args: vec!["test".into(), "--offline".into()],
            cwd: dir.to_path_buf(),
            envs: offline_envs(),
        });
    }
    if has_cola_rdza && !has_cargo_toml {
        return Err(format!(
            "{}: projekt ma tylko Cola.rdza, a cola nie jest w PATH",
            dir.display()
        ));
    }
    Ok(CmdSpec {
        program: "cargo".into(),
        args: vec!["test".into(), "--offline".into()],
        cwd: dir.to_path_buf(),
        envs: offline_envs(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct CmdOutput {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u128,
}

fn test_timeout() -> Duration {
    std::env::var("ZLOM_AI_TEST_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|s| *s > 0)
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(1800))
}

/// Uruchamia komendę offline: środowisko bez proxy i bez
/// konfiguracji ollamy, limit czasu i rozmiaru wyjścia (4 MiB
/// na strumień), sekrety redagowane z wyjścia.
pub fn run_spec(spec: &CmdSpec) -> Result<CmdOutput, String> {
    run_spec_timeout(spec, test_timeout())
}

pub fn run_spec_timeout(spec: &CmdSpec, timeout: Duration) -> Result<CmdOutput, String> {
    let started = Instant::now();
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &spec.envs {
        cmd.env(key, value);
    }
    for var in [
        "http_proxy",
        "https_proxy",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "all_proxy",
        "ZLOM_AI_OLLAMA",
        "ZLOM_AI_OLLAMA_MODEL",
    ] {
        cmd.env_remove(var);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e} (czy program jest w PATH?)", spec.program))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let cap = 4 * 1024 * 1024;
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.take(cap + 1).read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = err_pipe.as_mut() {
            let _ = pipe.take(cap + 1).read_to_end(&mut buf);
        }
        buf
    });
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{}: przekroczony limit czasu {} s",
                    spec.display(),
                    timeout.as_secs()
                ));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    Ok(CmdOutput {
        success: status.success(),
        code: status.code(),
        stdout: learning::redact_secrets(&String::from_utf8_lossy(&stdout)),
        stderr: learning::redact_secrets(&String::from_utf8_lossy(&stderr)),
        duration_ms: started.elapsed().as_millis(),
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TestSummary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    pub failed_names: Vec<String>,
    pub error_lines: Vec<String>,
}

/// Parser wyjścia cargo/cola test: sumuje `test result:` ze
/// wszystkich zestawów, zbiera nazwy padniętych testów (sekcja
/// failures: i linie `test X ... FAILED`) oraz pierwsze linie
/// błędów kompilacji i panik.
pub fn parse_test_output(text: &str) -> TestSummary {
    let mut summary = TestSummary::default();
    let mut in_failures = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("test result:") {
            in_failures = false;
            for part in rest.split(';') {
                let part = part.trim();
                let mut words = part.split_whitespace();
                // "ok. 12 passed" / "FAILED. 1 failed" / "2 ignored"
                let numbers: Vec<&str> = words.by_ref().collect();
                if numbers.len() >= 2 {
                    if let Ok(count) = numbers[numbers.len() - 2].parse::<usize>() {
                        match numbers[numbers.len() - 1] {
                            "passed" => summary.passed += count,
                            "failed" => summary.failed += count,
                            "ignored" => summary.ignored += count,
                            _ => {}
                        }
                    }
                }
            }
            continue;
        }
        if trimmed == "failures:" {
            in_failures = true;
            continue;
        }
        if in_failures {
            if trimmed.is_empty() {
                in_failures = false;
            } else if !trimmed.starts_with("----") && !trimmed.contains("panicked") {
                let name = trimmed.trim_end_matches(':').to_string();
                if !summary.failed_names.contains(&name) {
                    summary.failed_names.push(name);
                }
                continue;
            }
        }
        if let Some(rest) = trimmed.strip_prefix("test ") {
            if let Some(name) = rest.strip_suffix(" ... FAILED") {
                let name = name.to_string();
                if !summary.failed_names.contains(&name) {
                    summary.failed_names.push(name);
                }
                continue;
            }
        }
        if (trimmed.starts_with("error") || trimmed.contains("panicked at"))
            && summary.error_lines.len() < 10
            && !summary.error_lines.iter().any(|l| l == trimmed)
        {
            summary.error_lines.push(trimmed.to_string());
        }
    }
    summary
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModuleResult {
    pub name: String,
    pub dir: PathBuf,
    pub command: String,
    pub summary: TestSummary,
    pub success: bool,
    pub skipped: bool,
    pub verdict_override: Option<&'static str>,
    pub duration_ms: u128,
    pub error: Option<String>,
    pub output_tail: String,
}

impl ModuleResult {
    pub fn verdict(&self) -> &'static str {
        if let Some(verdict) = self.verdict_override {
            verdict
        } else if self.skipped {
            "SKIP"
        } else if self.success {
            "OK"
        } else {
            "FAIL"
        }
    }
}

/// Testuje jeden projekt offline; błędy uruchomienia lądują
/// w wyniku, nie jako Err, żeby `test all` szedł dalej.
pub fn run_project(name: &str, dir: &Path) -> ModuleResult {
    let spec = match test_command(dir) {
        Ok(spec) => spec,
        Err(e) => {
            return ModuleResult {
                name: name.to_string(),
                dir: dir.to_path_buf(),
                command: String::new(),
                summary: TestSummary::default(),
                success: false,
                skipped: false,
                verdict_override: None,
                duration_ms: 0,
                error: Some(e),
                output_tail: String::new(),
            }
        }
    };
    let command = spec.display();
    match run_spec(&spec) {
        Ok(output) => {
            let combined = format!("{}\n{}", output.stdout, output.stderr);
            let summary = parse_test_output(&combined);
            let success = output.success && summary.failed == 0;
            let tail: Vec<&str> = combined.lines().rev().take(30).collect();
            ModuleResult {
                name: name.to_string(),
                dir: dir.to_path_buf(),
                command,
                summary,
                success,
                skipped: false,
                verdict_override: None,
                duration_ms: output.duration_ms,
                error: None,
                output_tail: tail.into_iter().rev().collect::<Vec<_>>().join("\n"),
            }
        }
        Err(e) => ModuleResult {
            name: name.to_string(),
            dir: dir.to_path_buf(),
            command,
            summary: TestSummary::default(),
            success: false,
            skipped: false,
            verdict_override: None,
            duration_ms: 0,
            error: Some(e),
            output_tail: String::new(),
        },
    }
}

/// Testuje moduł z rejestru: projekt cargo/cola, skan ClamAV
/// albo audyt auditd. SKIP (brak clamscan/narzędzi auditd)
/// nie jest porażką zestawu w `test all`; INFECTED/WARN/ERROR są.
pub fn run_module(
    module: &ModuleInfo,
    root: &Path,
    home: Option<&Path>,
    lang: Lang,
) -> ModuleResult {
    match module.kind {
        ModuleKind::Project => run_project(module.name, &root.join(module.dir)),
        ModuleKind::Clamav => {
            let report = clamav::scan_path(root, true, None, home, lang);
            let skipped = report.verdict == clamav::Verdict::Skip;
            ModuleResult {
                name: module.name.to_string(),
                dir: root.to_path_buf(),
                command: "zlom-ai test clamav .".into(),
                summary: TestSummary {
                    passed: report.scanned_files.unwrap_or(0),
                    failed: report.infected.len(),
                    ignored: 0,
                    failed_names: report
                        .infected
                        .iter()
                        .map(|f| format!("{}: {}", f.path, f.signature))
                        .collect(),
                    error_lines: Vec::new(),
                },
                success: matches!(report.verdict, clamav::Verdict::Ok | clamav::Verdict::Skip),
                skipped,
                verdict_override: Some(report.verdict.code()),
                duration_ms: report.duration_ms,
                error: report.message.clone(),
                output_tail: clamav::format_report(&report, lang),
            }
        }
        ModuleKind::Auditd => {
            let report = auditd::audit("today", home, lang);
            let skipped = report.verdict == auditd::Verdict::Skip;
            ModuleResult {
                name: module.name.to_string(),
                dir: root.to_path_buf(),
                command: "zlom-ai test auditd".into(),
                summary: TestSummary {
                    passed: report.summary.total,
                    failed: report.warnings.len(),
                    ignored: 0,
                    failed_names: report.warnings.clone(),
                    error_lines: Vec::new(),
                },
                success: matches!(report.verdict, auditd::Verdict::Ok | auditd::Verdict::Skip),
                skipped,
                verdict_override: Some(report.verdict.code()),
                duration_ms: report.duration_ms,
                error: report.message.clone(),
                output_tail: auditd::format_report(&report, lang),
            }
        }
        ModuleKind::Wazuh => {
            let report = wazuh::audit(None, home, lang);
            let skipped = report.verdict == wazuh::Verdict::Skip;
            ModuleResult {
                name: module.name.to_string(),
                dir: root.to_path_buf(),
                command: "zlom-ai test wazuh".into(),
                summary: TestSummary {
                    passed: report.alerts.total,
                    failed: report.alerts.critical_count + report.warnings.len(),
                    ignored: 0,
                    failed_names: report.warnings.clone(),
                    error_lines: Vec::new(),
                },
                success: matches!(report.verdict, wazuh::Verdict::Ok | wazuh::Verdict::Skip),
                skipped,
                verdict_override: Some(report.verdict.code()),
                duration_ms: report.duration_ms,
                error: report.message.clone(),
                output_tail: wazuh::format_report(&report, lang),
            }
        }
        ModuleKind::Opendkim => {
            let report = opendkim::audit(None, None, false, home, lang);
            let skipped = report.verdict == opendkim::Verdict::Skip;
            ModuleResult {
                name: module.name.to_string(),
                dir: root.to_path_buf(),
                command: "zlom-ai test opendkim".into(),
                summary: TestSummary {
                    passed: if report.config.exists { 1 } else { 0 },
                    failed: report.warnings.len(),
                    ignored: 0,
                    failed_names: report.warnings.clone(),
                    error_lines: Vec::new(),
                },
                success: matches!(
                    report.verdict,
                    opendkim::Verdict::Ok | opendkim::Verdict::Skip
                ),
                skipped,
                verdict_override: Some(report.verdict.code()),
                duration_ms: report.duration_ms,
                error: report.message.clone(),
                output_tail: opendkim::format_report(&report, lang),
            }
        }
        ModuleKind::Meth => {
            let report = meth::analyze(None, Some(root), home, lang);
            let skipped = report.verdict == meth::Verdict::Skip;
            ModuleResult {
                name: module.name.to_string(),
                dir: root.to_path_buf(),
                command: "zlom-ai test meth".into(),
                summary: TestSummary {
                    passed: report.files.len(),
                    failed: report.warnings.len(),
                    ignored: report.infos.len(),
                    failed_names: report.warnings.clone(),
                    error_lines: Vec::new(),
                },
                success: matches!(report.verdict, meth::Verdict::Ok | meth::Verdict::Skip),
                skipped,
                verdict_override: Some(report.verdict.code()),
                duration_ms: report.duration_ms,
                error: report.message.clone(),
                output_tail: meth::format_report(&report, lang),
            }
        }
    }
}

pub fn format_results(results: &[ModuleResult], lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = Vec::new();
    for result in results {
        lines.push(format!(
            "[{}] {} ({}): {} passed, {} failed, {} ignored, {:.1} s{}",
            result.verdict(),
            result.name,
            result.command,
            result.summary.passed,
            result.summary.failed,
            result.summary.ignored,
            result.duration_ms as f64 / 1000.0,
            match &result.error {
                Some(e) => format!(" — {e}"),
                None => String::new(),
            }
        ));
        for name in &result.summary.failed_names {
            lines.push(format!(
                "    {}: {name}",
                if pl { "padnięty test" } else { "failed test" }
            ));
        }
        for error in &result.summary.error_lines {
            lines.push(format!("    {error}"));
        }
    }
    let passed: usize = results.iter().map(|r| r.summary.passed).sum();
    let failed: usize = results.iter().map(|r| r.summary.failed).sum();
    let ignored: usize = results.iter().map(|r| r.summary.ignored).sum();
    let ok_modules = results.iter().filter(|r| r.success && !r.skipped).count();
    let skipped_modules = results.iter().filter(|r| r.skipped).count();
    lines.push(format!(
        "{}: {}/{} {}, {} passed, {} failed, {} ignored",
        if pl { "werdykt" } else { "verdict" },
        ok_modules,
        results.len(),
        if pl { "modułów OK" } else { "modules OK" },
        passed,
        failed,
        ignored
    ));
    if skipped_modules > 0 {
        lines.push(format!(
            "    {skipped_modules} {} (SKIP to nie porażka zestawu)",
            if pl {
                "modułów pominiętych"
            } else {
                "modules skipped (SKIP is not a suite failure)"
            }
        ));
    }
    lines.join("\n")
}

pub fn results_json(results: &[ModuleResult]) -> String {
    let items: Vec<String> = results
        .iter()
        .map(|r| {
            let failed: Vec<String> = r
                .summary
                .failed_names
                .iter()
                .map(|n| format!("\"{}\"", json_escape(n)))
                .collect();
            let errors: Vec<String> = r
                .summary
                .error_lines
                .iter()
                .map(|n| format!("\"{}\"", json_escape(n)))
                .collect();
            format!(
                "{{\"name\":\"{}\",\"dir\":\"{}\",\"command\":\"{}\",\"success\":{},\"skipped\":{},\"verdict\":\"{}\",\"passed\":{},\"failed\":{},\"ignored\":{},\"duration_ms\":{},\"failed_names\":[{}],\"error_lines\":[{}],\"error\":{}}}",
                json_escape(&r.name),
                json_escape(&r.dir.to_string_lossy()),
                json_escape(&r.command),
                r.success,
                r.skipped,
                r.verdict(),
                r.summary.passed,
                r.summary.failed,
                r.summary.ignored,
                r.duration_ms,
                failed.join(","),
                errors.join(","),
                r.error
                    .as_ref()
                    .map(|e| format!("\"{}\"", json_escape(e)))
                    .unwrap_or_else(|| "null".into())
            )
        })
        .collect();
    format!(
        "{{\"ok\":{},\"results\":[{}]}}",
        results.iter().all(|r| r.success),
        items.join(",")
    )
}

fn reports_dir(home: &Path) -> PathBuf {
    home.join("tests")
}

/// Zapisuje raport testów (0600) i wskaźnik ostatniego raportu.
pub fn save_report(home: &Path, results: &[ModuleResult], lang: Lang) -> Result<PathBuf, String> {
    let dir = reports_dir(home);
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("report-{ts}-{}.rdza", std::process::id()));
    let mut text = format!(
        "# zlom-ai test report {ts}\n{}\n\n",
        format_results(results, lang)
    );
    for result in results {
        if !result.output_tail.is_empty() {
            text.push_str(&format!(
                "--- {} ({}) ---\n{}\n\n",
                result.name,
                result.dir.display(),
                learning::redact_secrets(&result.output_tail)
            ));
        }
    }
    learning::write_private(&path, &text)?;
    learning::write_private(
        &dir.join("last.rdza"),
        &format!("{}\n", path.to_string_lossy()),
    )?;
    Ok(path)
}

pub fn last_report(home: &Path) -> Result<String, String> {
    let pointer = reports_dir(home).join("last.rdza");
    let path_text = std::fs::read_to_string(&pointer).map_err(|_| {
        "brak raportu testów (najpierw: zlom-ai test run <modul> albo test all)".to_string()
    })?;
    let path = PathBuf::from(path_text.trim());
    // Raport musi leżeć w katalogu raportów (wskaźnik mógł zostać
    // podmieniony na cudzy plik).
    let dir = reports_dir(home)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(&dir) {
        return Err("wskaźnik raportu wskazuje poza ~/.zlom-ai/tests — odmawiam".into());
    }
    std::fs::read_to_string(&canonical).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- aplikacje testowe

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TestApp {
    pub name: &'static str,
    pub desc_pl: &'static str,
    pub desc_en: &'static str,
}

const APPS: &[TestApp] = &[
    TestApp {
        name: "buggy-rust",
        desc_pl: "crate Rust z celowymi błędami do poprawki regułami fixera",
        desc_en: "Rust crate with deliberate bugs for the rule fixer",
    },
    TestApp {
        name: "mould-ok",
        desc_pl: "program MOULD do check/run (+ legacy nawiasy do fix)",
        desc_en: "MOULD program for check/run (+ legacy brackets to fix)",
    },
    TestApp {
        name: "cx80-mix",
        desc_pl: "pomieszany plik CX80 do check/run (gdy cx80 dostępny)",
        desc_en: "mixed CX80 file for check/run (when cx80 is available)",
    },
    TestApp {
        name: "clamav-smoke",
        desc_pl: "ClamAV: czysty plik + EICAR generowany w kopii roboczej (SKIP bez clamscan)",
        desc_en: "ClamAV: clean file + EICAR generated in the work copy (SKIP without clamscan)",
    },
    TestApp {
        name: "audit-smoke",
        desc_pl: "auditd: parsowanie sztucznych logów audytu i anomalie (prawdziwy auditd SKIP bez narzędzi)",
        desc_en: "auditd: parsing synthetic audit logs and anomalies (real auditd SKIP without tools)",
    },
    TestApp {
        name: "wazuh-smoke",
        desc_pl: "Wazuh: syntetyczne alerts.json i ossec.conf (prawdziwy Wazuh SKIP bez instalacji)",
        desc_en: "Wazuh: synthetic alerts.json and ossec.conf (real Wazuh SKIP without installation)",
    },
    TestApp {
        name: "opendkim-smoke",
        desc_pl: "OpenDKIM: syntetyczny config i nagłówek DKIM-Signature offline (SKIP narzędzi bez instalacji)",
        desc_en: "OpenDKIM: synthetic config and DKIM-Signature header offline (tools SKIP without installation)",
    },
    TestApp {
        name: "meth-smoke",
        desc_pl: "meth: syntetyczny ELF generowany w kopii roboczej, metadata/hardening/.symtab",
        desc_en: "meth: synthetic ELF generated in the work copy, metadata/hardening/.symtab",
    },
    TestApp {
        name: "translations-smoke",
        desc_pl: "tłumaczenia py/rust/mould tam i z powrotem przez Translations",
        desc_en: "py/rust/mould round-trip translations via Translations",
    },
];

pub fn apps() -> &'static [TestApp] {
    APPS
}

pub fn app_by_name(name: &str) -> Option<&'static TestApp> {
    APPS.iter().find(|a| a.name == name)
}

/// Katalog test-apps: env, repo (--root/cwd), obok binarki,
/// na końcu ścieżka z czasu budowania (repo na telefonie).
pub fn find_apps_dir(root: Option<&Path>) -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("ZLOM_AI_TEST_APPS") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(root) = root {
        candidates.push(root.join("Programs/zlom-ai/test-apps"));
        candidates.push(root.join("test-apps"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        if let Some(repo) = find_repo_root(&cwd) {
            candidates.push(repo.join("Programs/zlom-ai/test-apps"));
        }
        candidates.push(cwd.join("Programs/zlom-ai/test-apps"));
        candidates.push(cwd.join("test-apps"));
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            if let Some(d) = dir {
                candidates.push(d.join("Programs/zlom-ai/test-apps"));
                candidates.push(d.join("test-apps"));
                dir = d.parent().map(|p| p.to_path_buf());
            }
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-apps"));
    candidates.into_iter().find(|p| p.is_dir())
}

fn copy_tree(src: &Path, dst: &Path, depth: usize) -> Result<(), String> {
    if depth > 8 {
        return Err("test-apps: za głębokie drzewo".into());
    }
    learning::ensure_private_dir(dst)?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{}: symlink w aplikacji testowej — odmawiam",
                path.display()
            ));
        }
        let name = entry.file_name();
        if name == "target" || name == ".git" {
            continue;
        }
        let target = dst.join(&name);
        if meta.is_dir() {
            copy_tree(&path, &target, depth + 1)?;
        } else if meta.is_file() {
            if meta.len() > 1024 * 1024 {
                return Err(format!(
                    "{}: za duży plik aplikacji testowej",
                    path.display()
                ));
            }
            std::fs::copy(&path, &target).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Kopiuje aplikację testową do świeżej kopii roboczej
/// w ~/.zlom-ai/test-apps-work/ — oryginał w repo nietknięty.
pub fn copy_app(name: &str, home: &Path, root: Option<&Path>) -> Result<PathBuf, String> {
    if app_by_name(name).is_none() {
        return Err(format!(
            "nieznana aplikacja testowa {name:?} (buggy-rust|mould-ok|cx80-mix|clamav-smoke|audit-smoke|wazuh-smoke|opendkim-smoke|meth-smoke|translations-smoke)"
        ));
    }
    let apps_dir = find_apps_dir(root)
        .ok_or_else(|| "nie znaleziono katalogu test-apps (ustaw ZLOM_AI_TEST_APPS)".to_string())?;
    let src = apps_dir.join(name);
    if !src.is_dir() {
        return Err(format!("brak aplikacji testowej {}", src.display()));
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let work = home
        .join("test-apps-work")
        .join(format!("{name}-{ts}-{}", std::process::id()));
    copy_tree(&src, &work, 0)?;
    Ok(work)
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppOutcome {
    pub success: bool,
    pub skipped: bool,
    pub output: String,
    pub summary: Option<TestSummary>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppResult {
    pub name: String,
    pub work_dir: PathBuf,
    pub before: AppOutcome,
    pub fix_text: String,
    pub after: Option<AppOutcome>,
}

impl AppResult {
    pub fn success(&self) -> bool {
        self.after
            .as_ref()
            .map(|a| a.success)
            .unwrap_or(self.before.success)
    }
}

fn run_app_once(name: &str, work: &Path, lang: Lang) -> AppOutcome {
    let pl = lang == Lang::Pl;
    match name {
        "buggy-rust" => {
            let result = run_project(name, work);
            AppOutcome {
                success: result.success,
                skipped: false,
                output: format_results(std::slice::from_ref(&result), lang),
                summary: Some(result.summary),
            }
        }
        "mould-ok" => {
            let file = work.join("main.mould");
            match mould_core::check_file(&file).and_then(|_| mould_core::run_file(&file)) {
                Ok(out) => AppOutcome {
                    success: out.contains("42"),
                    skipped: false,
                    output: format!("mould check ok, run: {}", out.trim()),
                    summary: None,
                },
                Err(e) => AppOutcome {
                    success: false,
                    skipped: false,
                    output: e,
                    summary: None,
                },
            }
        }
        "cx80-mix" => {
            let Some(cx80) = find_program("cx80") else {
                return AppOutcome {
                    success: false,
                    skipped: true,
                    output: if pl {
                        "cx80 niedostępny w PATH ani w cache RDZA — pomijam (zbuduj Programs/cx80)"
                            .into()
                    } else {
                        "cx80 not available in PATH or the RDZA cache — skipping (build Programs/cx80)".into()
                    },
                    summary: None,
                };
            };
            let file = work.join("przyklad.cx80");
            let check = run_spec(&CmdSpec {
                program: cx80.to_string_lossy().into_owned(),
                args: vec!["check".into(), file.to_string_lossy().into_owned()],
                cwd: work.to_path_buf(),
                envs: offline_envs(),
            });
            match check {
                Ok(out) if out.success => {
                    let run = run_spec(&CmdSpec {
                        program: cx80.to_string_lossy().into_owned(),
                        args: vec!["run".into(), file.to_string_lossy().into_owned()],
                        cwd: work.to_path_buf(),
                        envs: offline_envs(),
                    });
                    match run {
                        Ok(out) => AppOutcome {
                            success: out.success && out.stdout.contains("42"),
                            skipped: false,
                            output: format!("cx80 check ok, run:\n{}", out.stdout.trim()),
                            summary: None,
                        },
                        Err(e) => AppOutcome {
                            success: false,
                            skipped: false,
                            output: e,
                            summary: None,
                        },
                    }
                }
                Ok(out) => AppOutcome {
                    success: false,
                    skipped: false,
                    output: format!("cx80 check FAIL:\n{}{}", out.stdout, out.stderr),
                    summary: None,
                },
                Err(e) => AppOutcome {
                    success: false,
                    skipped: false,
                    output: e,
                    summary: None,
                },
            }
        }
        "clamav-smoke" => {
            // EICAR powstaje dopiero w kopii roboczej, nie w repo.
            if let Err(e) = clamav::write_eicar(work) {
                return AppOutcome {
                    success: false,
                    skipped: false,
                    output: e,
                    summary: None,
                };
            }
            let report = clamav::scan_path(work, true, None, None, lang);
            match report.verdict {
                clamav::Verdict::Skip => AppOutcome {
                    success: false,
                    skipped: true,
                    output: clamav::format_report(&report, lang),
                    summary: None,
                },
                _ => {
                    let eicar_found = report
                        .infected
                        .iter()
                        .any(|f| f.path.ends_with("eicar.com.txt"));
                    let clean_flagged = report
                        .infected
                        .iter()
                        .any(|f| f.path.ends_with("clean.txt"));
                    AppOutcome {
                        success: eicar_found && !clean_flagged,
                        skipped: false,
                        output: format!(
                            "{}\nEICAR wykryty: {}, czysty plik oflagowany: {}",
                            clamav::format_report(&report, lang),
                            eicar_found,
                            clean_flagged
                        ),
                        summary: None,
                    }
                }
            }
        }
        "audit-smoke" => {
            let log = std::fs::read_to_string(work.join("audit.log")).unwrap_or_default();
            let summary = auditd::parse_ausearch(&log);
            let parsed_ok = summary.total > 0
                && summary.failed_logins > 0
                && !summary.exec_from_tmp.is_empty()
                && !summary.sensitive_changes.is_empty();
            let real = auditd::audit("today", None, lang);
            AppOutcome {
                success: parsed_ok,
                skipped: false,
                output: format!(
                    "parsowanie sztucznych logów: {} zdarzeń, {} nieudanych logowań, exec z /tmp: {}, zmiany wrażliwych plików: {}\nprawdziwy auditd: [{}]{}",
                    summary.total,
                    summary.failed_logins,
                    summary.exec_from_tmp.join(", "),
                    summary.sensitive_changes.join(", "),
                    real.verdict.code(),
                    real.message
                        .as_ref()
                        .map(|m| format!(" {m}"))
                        .unwrap_or_default()
                ),
                summary: None,
            }
        }
        "wazuh-smoke" => {
            let alerts = work.join("alerts.json");
            let report = wazuh::audit(Some(&alerts), None, lang);
            let config_ok = {
                // Fragment ossec.conf w kopii jako mini-home Wazuh.
                let fake_home = work.join("ossec");
                let info = wazuh::parse_config(&fake_home);
                info.exists && !info.sections.is_empty()
            };
            let parsed_ok = report.alerts.total > 0
                && report.alerts.critical_count > 0
                && !report.alerts.fim_changes.is_empty()
                && report.alerts.failed_logins > 0;
            AppOutcome {
                success: parsed_ok && config_ok,
                skipped: false,
                output: format!(
                    "{}\nconfig fragment ok: {config_ok}",
                    wazuh::format_report(&report, lang)
                ),
                summary: None,
            }
        }
        "opendkim-smoke" => {
            // Sztuczny klucz powstaje dopiero w kopii roboczej
            // (0600), nie leży w repo; treści nikt nie czyta.
            let keys_dir = work.join("keys");
            let _ = std::fs::create_dir_all(&keys_dir);
            let key_path = keys_dir.join("mail.private");
            let _ = std::fs::write(&key_path, "SZTUCZNY-KLUCZ-TESTOWY\n");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
            }
            let report = opendkim::audit(
                Some(&work.join("opendkim.conf")),
                Some(&work.join("wiadomosc.eml")),
                false,
                None,
                lang,
            );
            let parsed_ok = report.config.exists
                && report.config.mode.as_deref() == Some("sv")
                && report
                    .signature
                    .as_ref()
                    .map(|sig| sig.present && sig.problems.is_empty())
                    .unwrap_or(false);
            AppOutcome {
                success: parsed_ok && report.verdict == opendkim::Verdict::Ok,
                skipped: false,
                output: format!(
                    "{}\nprawdziwy opendkim: {}",
                    opendkim::format_report(&report, lang),
                    if opendkim::find_opendkim().is_some() {
                        "dostępny"
                    } else {
                        "SKIP (brak instalacji, część narzędziowa pominięta)"
                    }
                ),
                summary: None,
            }
        }
        "meth-smoke" => {
            // Syntetyczny ELF powstaje dopiero w kopii roboczej.
            let file = work.join("synthetic");
            if let Err(e) = std::fs::write(&file, meth::synthetic_elf()) {
                return AppOutcome {
                    success: false,
                    skipped: false,
                    output: e.to_string(),
                    summary: None,
                };
            }
            let report = meth::analyze(Some(&file), None, None, lang);
            let parsed_ok = report.files.len() == 1
                && report.files[0].kind == "ELF"
                && report.warnings.iter().any(|w| w.contains(".symtab"))
                && !report
                    .warnings
                    .iter()
                    .any(|w| w.contains("entropia") || w.contains("PIE"));
            AppOutcome {
                success: parsed_ok,
                skipped: false,
                output: format!(
                    "{}\nrdza meth: {}",
                    meth::format_report(&report, lang),
                    if meth::find_rdza(None).is_some() {
                        "dostępna (preferowana droga)"
                    } else {
                        "brak, wbudowany parser"
                    }
                ),
                summary: None,
            }
        }
        "translations-smoke" => {
            let mut lines = Vec::new();
            let mut ok = true;
            let cases: [(&str, translations::Language, translations::Language, &str); 4] = [
                (
                    "przyklad.py",
                    translations::Language::Python,
                    translations::Language::Rust,
                    "println!",
                ),
                (
                    "przyklad.rs",
                    translations::Language::Rust,
                    translations::Language::Python,
                    "print",
                ),
                (
                    "przyklad.mould",
                    translations::Language::Mould,
                    translations::Language::Rust,
                    "println!",
                ),
                (
                    "przyklad.py",
                    translations::Language::Python,
                    translations::Language::Mould,
                    "print[",
                ),
            ];
            for (file, from, to, expect) in cases {
                let source = std::fs::read_to_string(work.join(file)).unwrap_or_default();
                match translations::translate(&source, from, to) {
                    Ok(out) if out.contains(expect) => {
                        lines.push(format!("{} {}->{} ok", file, from.name(), to.name()))
                    }
                    Ok(out) => {
                        ok = false;
                        lines.push(format!(
                            "{} {}->{}: brak {expect:?} w wyniku:\n{out}",
                            file,
                            from.name(),
                            to.name()
                        ));
                    }
                    Err(e) => {
                        ok = false;
                        lines.push(format!("{} {}->{}: {e}", file, from.name(), to.name()));
                    }
                }
            }
            AppOutcome {
                success: ok,
                skipped: false,
                output: lines.join("\n"),
                summary: None,
            }
        }
        _ => AppOutcome {
            success: false,
            skipped: true,
            output: format!("nieznana aplikacja {name}"),
            summary: None,
        },
    }
}

/// `test app <nazwa> [--apply]`: kopia robocza, wynik przed,
/// plan poprawek (dry-run), po --apply poprawki i wynik po.
pub fn run_app(
    name: &str,
    home: &Path,
    root: Option<&Path>,
    apply: bool,
    lang: Lang,
) -> Result<AppResult, String> {
    let work = copy_app(name, home, root)?;
    let before = run_app_once(name, &work, lang);
    let options = fixer::FixOptions {
        apply,
        only: fixer::default_only(),
        lang,
    };
    let report = fixer::fix_project(&work, &options, Some(home))?;
    let fix_text = fixer::format_fix_report(&report, lang);
    let after = if apply {
        Some(run_app_once(name, &work, lang))
    } else {
        None
    };
    Ok(AppResult {
        name: name.to_string(),
        work_dir: work,
        before,
        fix_text,
        after,
    })
}

pub fn format_app_result(result: &AppResult, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = vec![
        format!(
            "{} {} ({}: {})",
            if pl { "aplikacja testowa" } else { "test app" },
            result.name,
            if pl { "kopia robocza" } else { "work copy" },
            result.work_dir.display()
        ),
        format!(
            "[{}] {}:\n{}",
            if result.before.skipped {
                "SKIP"
            } else if result.before.success {
                "OK"
            } else {
                "FAIL"
            },
            if pl { "przed poprawką" } else { "before fix" },
            result.before.output
        ),
        result.fix_text.clone(),
    ];
    match &result.after {
        Some(after) => lines.push(format!(
            "[{}] {}:\n{}",
            if after.skipped {
                "SKIP"
            } else if after.success {
                "OK"
            } else {
                "FAIL"
            },
            if pl { "po poprawce" } else { "after fix" },
            after.output
        )),
        None => lines.push(if pl {
            "po poprawce: nie zastosowano (dry-run; dodaj --apply, kopia robocza jest bezpieczna)"
                .into()
        } else {
            "after fix: not applied (dry-run; add --apply, the work copy is safe)".into()
        }),
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cargo_output_sums_suites() {
        let text = "\
running 3 tests
test a ... ok
test b ... FAILED
test c ... ignored

failures:

---- b stdout ----
thread 'b' panicked at src/lib.rs:5:5:
assertion failed

failures:
    b

test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out

running 2 tests
test d ... ok
test e ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
";
        let summary = parse_test_output(text);
        assert_eq!(summary.passed, 3);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.ignored, 1);
        assert_eq!(summary.failed_names, vec!["b".to_string()]);
        assert!(
            summary.error_lines.iter().any(|l| l.contains("panicked")),
            "{summary:?}"
        );
    }

    #[test]
    fn parse_compile_errors() {
        let text = "error[E0384]: cannot assign twice\n  --> src/lib.rs:9:5\nerror: could not compile `x`\n";
        let summary = parse_test_output(text);
        assert_eq!(summary.passed, 0);
        assert_eq!(summary.error_lines.len(), 2);
    }

    #[test]
    fn offline_command_env_and_choice() {
        let dir = std::env::temp_dir().join(format!("zlom-ai-cmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
        let spec = test_command(&dir).unwrap();
        // Bez coli w PATH (środowisko testowe) wybór to cargo offline;
        // z colą i Cargo.rdza byłaby cola — tu nie ma Cargo.rdza.
        assert_eq!(spec.program, "cargo");
        assert!(spec.args.iter().any(|a| a == "--offline"));
        assert!(spec
            .envs
            .iter()
            .any(|(k, v)| k == "CARGO_NET_OFFLINE" && v == "true"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn modules_registry_complete() {
        let names: Vec<&str> = modules().iter().map(|m| m.name).collect();
        for expected in [
            "zlom",
            "rdza-cola",
            "mould",
            "translations",
            "swapsrv",
            "cx80",
            "zlom-edit",
            "zlom-proc",
            "zlom-db",
            "zlom-dev",
            "zlom-ai",
            "zlom-usb",
            "clamav",
            "auditd",
            "wazuh",
            "opendkim",
            "meth",
        ] {
            assert!(names.contains(&expected), "{names:?}");
        }
    }
}
