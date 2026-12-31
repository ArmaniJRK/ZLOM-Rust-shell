//! Aplikacja audytująca zlom-ai: jeden łączny audyt ekosystemu
//! ZLOM (12 programów) i modułów bezpieczeństwa (ClamAV, auditd,
//! Wazuh, OpenDKIM), historia audytów z trendem oraz harmonogram
//! okresowego testowania (`audit schedule`, `audit daemon`).
//!
//! Zasady jak w całym zlom-ai: offline, zero telemetrii, raporty
//! lokalnie 0600 w `~/.zlom-ai/audits/`, harmonogram domyślnie
//! WYŁĄCZONY — włącza go dopiero świadoma komenda użytkownika
//! (`audit schedule --every ... --apply` albo `audit daemon`).
//! SKIP (brak narzędzia, np. auditd/Wazuh/OpenDKIM na Termuxie)
//! nie jest porażką audytu, ale jest jawnie liczony w raporcie.

use crate::config::Lang;
use crate::learning;
use crate::ollama::json_escape;
use crate::swapsrv_autostart;
use crate::tester::{self, ModuleKind, ModuleResult};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Zakres audytu: wszystko, tylko bezpieczeństwo, tylko programy
/// albo jawna lista modułów.
#[derive(Debug, Clone, PartialEq)]
pub enum Scope {
    All,
    Security,
    Modules,
    List(Vec<String>),
}

impl Scope {
    pub fn parse(text: &str) -> Result<Scope, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "all" | "wszystko" | "wszystkie" => Ok(Scope::All),
            "security" | "bezpieczenstwo" | "bezpieczeństwo" => Ok(Scope::Security),
            "modules" | "moduly" | "moduły" | "programy" => Ok(Scope::Modules),
            other => {
                let names: Vec<String> = other
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if names.is_empty() {
                    return Err(format!(
                        "audit: zły zakres {text:?} (all|security|modules|lista,po,przecinku)"
                    ));
                }
                for name in &names {
                    if tester::module_by_name(name).is_none() {
                        return Err(format!(
                            "audit: nieznany moduł {name:?} (zlom-ai test modules)"
                        ));
                    }
                }
                Ok(Scope::List(names))
            }
        }
    }

    pub fn code(&self) -> String {
        match self {
            Scope::All => "all".into(),
            Scope::Security => "security".into(),
            Scope::Modules => "modules".into(),
            Scope::List(names) => names.join(","),
        }
    }
}

/// Moduły bezpieczeństwa w rejestrze testera.
pub fn is_security(kind: ModuleKind) -> bool {
    kind != ModuleKind::Project
}

/// Nazwy modułów dla zakresu. Dla `all` lista programów pochodzi
/// z indexu SWAPSRV, gdy serwer odpowiada (programy ekosystemu
/// z indexu ∩ rejestr testera); bez serwera — lista wbudowana.
/// Zwraca (nazwy, źródło listy).
pub fn scope_modules(scope: &Scope, use_index: bool) -> (Vec<String>, &'static str) {
    let all: Vec<String> = tester::modules()
        .iter()
        .map(|m| m.name.to_string())
        .collect();
    match scope {
        Scope::Security => (
            tester::modules()
                .iter()
                .filter(|m| is_security(m.kind))
                .map(|m| m.name.to_string())
                .collect(),
            "builtin",
        ),
        Scope::Modules => (
            tester::modules()
                .iter()
                .filter(|m| !is_security(m.kind))
                .map(|m| m.name.to_string())
                .collect(),
            "builtin",
        ),
        Scope::List(names) => (names.clone(), "list"),
        Scope::All => {
            if use_index {
                if let Some(index_names) = swapsrv_autostart::fetch_index_program_names() {
                    let mut names: Vec<String> = all
                        .iter()
                        .filter(|n| {
                            index_names.iter().any(|i| i == *n)
                                || tester::module_by_name(n)
                                    .map(|m| is_security(m.kind))
                                    .unwrap_or(false)
                        })
                        .cloned()
                        .collect();
                    // Index może znać programy spoza rejestru — nie
                    // testujemy ich (brak modułu testowego), ale
                    // bezpieczeństwo zawsze wchodzi do audytu.
                    if names.len() >= 4 {
                        names.sort_by_key(|n| all.iter().position(|a| a == n).unwrap_or(99));
                        return (names, "swapsrv-index");
                    }
                }
            }
            (all, "builtin")
        }
    }
}

/// Wynik jednego modułu w audycie (spłaszczony ModuleResult).
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub name: String,
    pub verdict: String,
    pub success: bool,
    pub skipped: bool,
    pub passed: usize,
    pub failed: usize,
    pub duration_ms: u128,
    pub detail: String,
}

impl From<&ModuleResult> for AuditEntry {
    fn from(r: &ModuleResult) -> Self {
        AuditEntry {
            name: r.name.clone(),
            verdict: r.verdict().to_string(),
            success: r.success,
            skipped: r.skipped,
            passed: r.summary.passed,
            failed: r.summary.failed,
            duration_ms: r.duration_ms,
            detail: r
                .error
                .clone()
                .unwrap_or_else(|| r.summary.failed_names.join("; ")),
        }
    }
}

/// Werdykt łączny audytu. SKIP nie psuje werdyktu; INFECTED
/// i CRITICAL są najgorsze, potem FAIL/ERROR, potem WARN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditVerdict {
    Ok,
    Warn,
    Fail,
    Critical,
}

impl AuditVerdict {
    pub fn code(self) -> &'static str {
        match self {
            AuditVerdict::Ok => "OK",
            AuditVerdict::Warn => "WARN",
            AuditVerdict::Fail => "FAIL",
            AuditVerdict::Critical => "CRITICAL",
        }
    }
    pub fn exit_code(self) -> i32 {
        match self {
            AuditVerdict::Ok => 0,
            AuditVerdict::Warn => 1,
            AuditVerdict::Fail => 2,
            AuditVerdict::Critical => 3,
        }
    }
    /// Ranga do trendu/powiadomień: wyższa = gorzej.
    pub fn rank(self) -> u32 {
        match self {
            AuditVerdict::Ok => 0,
            AuditVerdict::Warn => 1,
            AuditVerdict::Fail => 2,
            AuditVerdict::Critical => 3,
        }
    }
    pub fn parse(text: &str) -> Option<AuditVerdict> {
        match text {
            "OK" => Some(AuditVerdict::Ok),
            "WARN" => Some(AuditVerdict::Warn),
            "FAIL" => Some(AuditVerdict::Fail),
            "CRITICAL" => Some(AuditVerdict::Critical),
            _ => None,
        }
    }
}

pub fn combined_verdict(entries: &[AuditEntry]) -> AuditVerdict {
    let mut verdict = AuditVerdict::Ok;
    for e in entries {
        let v = match e.verdict.as_str() {
            "INFECTED" | "CRITICAL" => AuditVerdict::Critical,
            "FAIL" | "ERROR" => AuditVerdict::Fail,
            "WARN" => AuditVerdict::Warn,
            _ => AuditVerdict::Ok, // OK i SKIP
        };
        if v.rank() > verdict.rank() {
            verdict = v;
        }
    }
    verdict
}

/// Trend względem poprzedniego audytu tego samego zakresu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    First,
    Better,
    Worse,
    Same,
}

impl Trend {
    pub fn code(self) -> &'static str {
        match self {
            Trend::First => "first",
            Trend::Better => "better",
            Trend::Worse => "worse",
            Trend::Same => "same",
        }
    }
    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Trend::First, Lang::Pl) => "pierwszy audyt (brak porównania)",
            (Trend::First, Lang::En) => "first audit (nothing to compare)",
            (Trend::Better, Lang::Pl) => "lepiej niż poprzedni audyt",
            (Trend::Better, Lang::En) => "better than the previous audit",
            (Trend::Worse, Lang::Pl) => "gorzej niż poprzedni audyt",
            (Trend::Worse, Lang::En) => "worse than the previous audit",
            (Trend::Same, Lang::Pl) => "bez zmian względem poprzedniego audytu",
            (Trend::Same, Lang::En) => "unchanged vs the previous audit",
        }
    }
}

pub fn trend(current: AuditVerdict, previous: Option<AuditVerdict>) -> Trend {
    match previous {
        None => Trend::First,
        Some(prev) if current.rank() < prev.rank() => Trend::Better,
        Some(prev) if current.rank() > prev.rank() => Trend::Worse,
        Some(_) => Trend::Same,
    }
}

/// Pełny raport audytu.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditReport {
    pub ts: u64,
    pub scope: String,
    pub source: String,
    pub entries: Vec<AuditEntry>,
    pub verdict: AuditVerdict,
    pub trend: Trend,
    pub previous_verdict: Option<String>,
    pub duration_ms: u128,
    pub swapsrv: Option<SwapSrvStatus>,
}

impl AuditReport {
    pub fn count(&self, verdict: &str) -> usize {
        self.entries.iter().filter(|e| e.verdict == verdict).count()
    }
    pub fn skipped(&self) -> usize {
        self.entries.iter().filter(|e| e.skipped).count()
    }
    pub fn problems(&self) -> Vec<&AuditEntry> {
        self.entries
            .iter()
            .filter(|e| {
                matches!(
                    e.verdict.as_str(),
                    "WARN" | "FAIL" | "ERROR" | "INFECTED" | "CRITICAL"
                )
            })
            .collect()
    }
}

/// Status SWAPSRV w audycie: autostart, index, bind.
#[derive(Debug, Clone, PartialEq)]
pub struct SwapSrvStatus {
    pub running: bool,
    pub autostart_enabled: bool,
    pub index_programs: Option<usize>,
    pub bind: String,
    pub bind_localhost_only: bool,
}

pub fn swapsrv_status() -> SwapSrvStatus {
    let health = swapsrv_autostart::health();
    let bind = swapsrv_autostart::configured_bind();
    SwapSrvStatus {
        running: health.is_some(),
        autostart_enabled: swapsrv_autostart::autostart_enabled(),
        index_programs: health
            .as_ref()
            .and_then(|_| swapsrv_autostart::fetch_index_program_names())
            .map(|names| names.len()),
        bind_localhost_only: swapsrv_autostart::bind_is_localhost(&bind),
        bind,
    }
}

pub fn audits_dir(home: &Path) -> PathBuf {
    home.join("audits")
}

fn audit_file_name(ts: u64, scope: &str) -> String {
    let safe: String = scope
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("audit-{ts}-{safe}.rdza")
}

/// Zapisuje raport audytu (0600) + wskaźnik last.rdza i rotuje
/// historię do ostatnich 100 audytów.
pub fn save_audit(home: &Path, report: &AuditReport, lang: Lang) -> Result<PathBuf, String> {
    let dir = audits_dir(home);
    learning::ensure_private_dir(&dir)?;
    let mut path = dir.join(audit_file_name(report.ts, &report.scope));
    if path.exists() {
        path = dir.join(format!(
            "audit-{}-{}-{}.rdza",
            report.ts,
            report.scope.replace(',', "_"),
            std::process::id()
        ));
    }
    learning::write_private(
        &path,
        &learning::redact_secrets(&format_report(report, lang)),
    )?;
    learning::write_private(
        &dir.join("last.rdza"),
        &format!(
            "ts = {}\nscope = \"{}\"\nverdict = \"{}\"\nfile = \"{}\"\n",
            report.ts,
            report.scope,
            report.verdict.code(),
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
    )?;
    // Rotacja: zostaw 100 najnowszych raportów audytu.
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().starts_with("audit-"))
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    while files.len() > 100 {
        let old = files.remove(0);
        let _ = std::fs::remove_file(old);
    }
    Ok(path)
}

/// Poprzedni werdykt audytu tego zakresu z historii (last.rdza
/// albo najnowszy plik zakresu). Czyta tylko nagłówek raportu.
pub fn previous_verdict(home: &Path, scope: &str) -> Option<AuditVerdict> {
    let dir = audits_dir(home);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with("audit-")
                        && n.contains(&format!("-{}.rdza", scope.replace(',', "_")))
                })
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    let last = files.pop()?;
    let text = std::fs::read_to_string(last).ok()?;
    for line in text.lines().take(10) {
        if let Some(v) = line.strip_prefix("verdict = ") {
            return AuditVerdict::parse(v.trim().trim_matches('"'));
        }
    }
    None
}

/// Ostatni raport audytu (tekst) albo błąd z podpowiedzią.
pub fn last_audit(home: &Path) -> Result<String, String> {
    let dir = audits_dir(home);
    let pointer = std::fs::read_to_string(dir.join("last.rdza"))
        .map_err(|_| "brak audytów — uruchom: zlom-ai audit all".to_string())?;
    let file = pointer
        .lines()
        .find_map(|l| l.strip_prefix("file = "))
        .map(|v| v.trim().trim_matches('"').to_string())
        .ok_or("uszkodzony wskaźnik ostatniego audytu")?;
    // Tylko nazwa pliku z katalogu audytów, bez ścieżek.
    let name = Path::new(&file)
        .file_name()
        .ok_or("uszkodzony wskaźnik ostatniego audytu")?;
    std::fs::read_to_string(dir.join(name))
        .map_err(|e| format!("nie mogę czytać ostatniego audytu: {e}"))
}

/// Lista historii audytów (najnowsze pierwsze, maks. `limit`).
pub fn audit_history(home: &Path, limit: usize) -> Vec<String> {
    let dir = audits_dir(home);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().starts_with("audit-"))
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files.reverse();
    files
        .into_iter()
        .take(limit)
        .map(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let head = std::fs::read_to_string(&p).unwrap_or_default();
            let verdict = head
                .lines()
                .take(10)
                .find_map(|l| l.strip_prefix("verdict = "))
                .map(|v| v.trim().trim_matches('"').to_string())
                .unwrap_or_else(|| "?".into());
            format!("{name}  [{verdict}]")
        })
        .collect()
}

/// Wykonuje audyt zakresu: każdy moduł osobno (porażka jednego
/// nie blokuje reszty), werdykt łączny, trend, zapis historii,
/// epizod samonauki bez treści raportów.
pub fn run_audit(
    scope: &Scope,
    root: &Path,
    home: &Path,
    lang: Lang,
    use_index: bool,
) -> AuditReport {
    let started = Instant::now();
    let (names, source) = scope_modules(scope, use_index);
    let mut entries = Vec::new();
    for name in &names {
        if let Some(module) = tester::module_by_name(name) {
            let result = tester::run_module(module, root, Some(home), lang);
            entries.push(AuditEntry::from(&result));
        }
    }
    let verdict = combined_verdict(&entries);
    let scope_code = scope.code();
    let prev = previous_verdict(home, &scope_code);
    let report = AuditReport {
        ts: now_secs(),
        scope: scope_code,
        source: source.to_string(),
        entries,
        verdict,
        trend: trend(verdict, prev),
        previous_verdict: prev.map(|v| v.code().to_string()),
        duration_ms: started.elapsed().as_millis(),
        swapsrv: Some(swapsrv_status()),
    };
    let _ = save_audit(home, &report, lang);
    let _ = learning::record_episode(
        home,
        "audit",
        &format!(
            "audit {} verdict {} problems {} skipped {}",
            report.scope,
            report.verdict.code(),
            report.problems().len(),
            report.skipped()
        ),
        "audit",
        verdict == AuditVerdict::Ok,
        &report.scope,
    );
    report
}

pub fn format_report(report: &AuditReport, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = vec![
        format!("ts = {}", report.ts),
        format!("scope = \"{}\"", report.scope),
        format!("verdict = \"{}\"", report.verdict.code()),
        format!(
            "[{}] {} {} ({}: {}): {} {}, {} SKIP, {:.1} s",
            report.verdict.code(),
            if pl { "audyt" } else { "audit" },
            report.scope,
            if pl {
                "lista programów"
            } else {
                "program list"
            },
            report.source,
            report.entries.len(),
            if pl { "modułów" } else { "modules" },
            report.skipped(),
            report.duration_ms as f64 / 1000.0
        ),
        format!(
            "    trend: {} ({})",
            report.trend.label(lang),
            report.previous_verdict.as_deref().unwrap_or("-")
        ),
    ];
    for e in &report.entries {
        lines.push(format!(
            "  [{:<8}] {:<14} {} passed, {} failed, {:.1} s{}",
            e.verdict,
            e.name,
            e.passed,
            e.failed,
            e.duration_ms as f64 / 1000.0,
            if e.detail.is_empty() {
                String::new()
            } else {
                format!(" — {}", e.detail)
            }
        ));
    }
    if let Some(s) = &report.swapsrv {
        lines.push(format!(
            "    SWAPSRV: {}, autostart {}, index: {} {}, bind {} {}",
            if s.running {
                if pl {
                    "działa"
                } else {
                    "running"
                }
            } else if pl {
                "nie działa"
            } else {
                "not running"
            },
            if s.autostart_enabled { "on" } else { "off" },
            s.index_programs
                .map(|n| n.to_string())
                .unwrap_or_else(|| "-".into()),
            if pl { "programów" } else { "programs" },
            s.bind,
            if s.bind_localhost_only {
                "(localhost)"
            } else if pl {
                "WARN: bind szerszy niż localhost"
            } else {
                "WARN: bind wider than localhost"
            }
        ));
    }
    let problems = report.problems();
    if problems.is_empty() {
        lines.push(format!(
            "    {}",
            if pl {
                "brak WARN/FAIL/ERROR/INFECTED/CRITICAL (SKIP to brak narzędzia, nie porażka)"
            } else {
                "no WARN/FAIL/ERROR/INFECTED/CRITICAL (SKIP means a missing tool, not a failure)"
            }
        ));
    } else {
        lines.push(format!(
            "    {}: {}",
            if pl { "problemy" } else { "problems" },
            problems
                .iter()
                .map(|e| format!("{}={}", e.name, e.verdict))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    lines.join("\n")
}

pub fn report_json(report: &AuditReport) -> String {
    let entries: Vec<String> = report
        .entries
        .iter()
        .map(|e| {
            format!(
                "{{\"name\":\"{}\",\"verdict\":\"{}\",\"success\":{},\"skipped\":{},\"passed\":{},\"failed\":{},\"duration_ms\":{},\"detail\":\"{}\"}}",
                json_escape(&e.name),
                e.verdict,
                e.success,
                e.skipped,
                e.passed,
                e.failed,
                e.duration_ms,
                json_escape(&e.detail)
            )
        })
        .collect();
    let swapsrv = match &report.swapsrv {
        Some(s) => format!(
            "{{\"running\":{},\"autostart\":{},\"index_programs\":{},\"bind\":\"{}\",\"bind_localhost_only\":{}}}",
            s.running,
            s.autostart_enabled,
            s.index_programs
                .map(|n| n.to_string())
                .unwrap_or_else(|| "null".into()),
            json_escape(&s.bind),
            s.bind_localhost_only
        ),
        None => "null".into(),
    };
    format!(
        "{{\"ok\":{},\"ts\":{},\"scope\":\"{}\",\"source\":\"{}\",\"verdict\":\"{}\",\"trend\":\"{}\",\"previous_verdict\":{},\"skipped\":{},\"duration_ms\":{},\"entries\":[{}],\"swapsrv\":{}}}",
        report.verdict == AuditVerdict::Ok,
        report.ts,
        json_escape(&report.scope),
        report.source,
        report.verdict.code(),
        report.trend.code(),
        report
            .previous_verdict
            .as_ref()
            .map(|v| format!("\"{v}\""))
            .unwrap_or_else(|| "null".into()),
        report.skipped(),
        report.duration_ms,
        entries.join(","),
        swapsrv
    )
}

// ---------------------------------------------------------- harmonogram

/// Interwał harmonogramu audytu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Every {
    Hours6,
    Hours12,
    Daily,
    Weekly,
}

impl Every {
    pub fn parse(text: &str) -> Result<Every, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "6h" | "6" => Ok(Every::Hours6),
            "12h" | "12" => Ok(Every::Hours12),
            "daily" | "24h" | "dziennie" | "codziennie" => Ok(Every::Daily),
            "weekly" | "7d" | "tygodniowo" => Ok(Every::Weekly),
            other => Err(format!(
                "audit schedule: zły interwał {other:?} (6h|12h|daily|weekly)"
            )),
        }
    }
    pub fn secs(self) -> u64 {
        match self {
            Every::Hours6 => 6 * 3600,
            Every::Hours12 => 12 * 3600,
            Every::Daily => 24 * 3600,
            Every::Weekly => 7 * 24 * 3600,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Every::Hours6 => "6h",
            Every::Hours12 => "12h",
            Every::Daily => "daily",
            Every::Weekly => "weekly",
        }
    }
    /// Wyrażenie dla ZLOM cron (`--every` przyjmuje np. 6h/1d/1w).
    pub fn cron_every(self) -> &'static str {
        match self {
            Every::Hours6 => "6h",
            Every::Hours12 => "12h",
            Every::Daily => "1d",
            Every::Weekly => "1w",
        }
    }
    /// OnCalendar dla systemd user timera.
    pub fn systemd_calendar(self) -> &'static str {
        match self {
            Every::Hours6 => "*-*-* 00/6:00:00",
            Every::Hours12 => "*-*-* 00/12:00:00",
            Every::Daily => "daily",
            Every::Weekly => "weekly",
        }
    }
}

/// Stan harmonogramu (`~/.zlom-ai/schedule.rdza`, 0600).
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    pub enabled: bool,
    pub every: Every,
    pub scope: String,
    pub notify: bool,
    pub backend: String,
    pub last_run: u64,
    pub next_run: u64,
    pub last_verdict: String,
    pub missed: u64,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule {
            enabled: false,
            every: Every::Daily,
            scope: "all".into(),
            notify: false,
            backend: "none".into(),
            last_run: 0,
            next_run: 0,
            last_verdict: String::new(),
            missed: 0,
        }
    }
}

pub fn schedule_path(home: &Path) -> PathBuf {
    home.join("schedule.rdza")
}

pub fn load_schedule(home: &Path) -> Schedule {
    let mut sched = Schedule::default();
    let Ok(text) = std::fs::read_to_string(schedule_path(home)) else {
        return sched;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim() {
            "enabled" => sched.enabled = value == "true",
            "every" => {
                if let Ok(e) = Every::parse(value) {
                    sched.every = e;
                }
            }
            "scope" => sched.scope = value.to_string(),
            "notify" => sched.notify = value == "true",
            "backend" => sched.backend = value.to_string(),
            "last_run" => sched.last_run = value.parse().unwrap_or(0),
            "next_run" => sched.next_run = value.parse().unwrap_or(0),
            "last_verdict" => sched.last_verdict = value.to_string(),
            "missed" => sched.missed = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    sched
}

pub fn save_schedule(home: &Path, sched: &Schedule) -> Result<(), String> {
    learning::ensure_private_dir(home)?;
    let text = format!(
        "# Harmonogram audytu zlom-ai (domyślnie wyłączony; włączasz\n\
         # świadomie: zlom-ai audit schedule --every daily --apply)\n\
         enabled = {}\nevery = \"{}\"\nscope = \"{}\"\nnotify = {}\n\
         backend = \"{}\"\nlast_run = {}\nnext_run = {}\n\
         last_verdict = \"{}\"\nmissed = {}\n",
        sched.enabled,
        sched.every.code(),
        sched.scope,
        sched.notify,
        sched.backend,
        sched.last_run,
        sched.next_run,
        sched.last_verdict,
        sched.missed
    );
    learning::write_private(&schedule_path(home), &text)
}

/// Ile biegów pominięto od `next_run` do `now` (daemon/cron nie
/// działał). 0, gdy harmonogram wyłączony albo termin nie minął.
pub fn missed_runs(sched: &Schedule, now: u64) -> u64 {
    if !sched.enabled || sched.next_run == 0 || now < sched.next_run {
        return 0;
    }
    1 + (now - sched.next_run) / sched.every.secs()
}

/// Plan instalacji harmonogramu (dry-run): co i gdzie zapisać.
#[derive(Debug, Clone, PartialEq)]
pub struct SchedulePlan {
    pub backend: String,
    pub description: String,
    pub command: Vec<String>,
}

/// Wybiera backend: ZLOM cron, gdy `zlom` dostępny; inaczej
/// systemd user timer, gdy `systemctl` dostępny; inaczej daemon.
/// Env ZLOM_AI_ZLOM / ZLOM_AI_SYSTEMCTL pozwalają podstawić fake
/// w testach; wartość "none" wyłącza backend.
pub fn plan_schedule(every: Every, scope: &Scope, notify: bool) -> SchedulePlan {
    let audit_cmd = {
        let mut cmd = vec!["zlom-ai".to_string(), "audit".to_string(), scope.code()];
        if notify {
            cmd.push("--notify".into());
        }
        cmd
    };
    if program_available("ZLOM_AI_ZLOM", "zlom") {
        let mut command = vec![
            "zlom".to_string(),
            "cron".into(),
            "add".into(),
            "--name".into(),
            "zlom-ai-audit".into(),
            "--every".into(),
            every.cron_every().into(),
            "--".into(),
        ];
        command.extend(audit_cmd);
        return SchedulePlan {
            backend: "zlom-cron".into(),
            description:
                "wpis ZLOM cron (wymaga działającego daemona cron ZLOM: zlom cron daemon --detach)"
                    .into(),
            command,
        };
    }
    if program_available("ZLOM_AI_SYSTEMCTL", "systemctl") {
        return SchedulePlan {
            backend: "systemd-user".into(),
            description: "systemd user timer ~/.config/systemd/user/zlom-ai-audit.timer (tylko Linux z systemd)".into(),
            command: vec![
                "systemctl".into(),
                "--user".into(),
                "enable".into(),
                "--now".into(),
                "zlom-ai-audit.timer".into(),
            ],
        };
    }
    SchedulePlan {
        backend: "daemon".into(),
        description: "brak zlom/systemctl: uruchom ręcznie zlom-ai audit daemon (działa tylko, gdy proces żyje)".into(),
        command: vec!["zlom-ai".into(), "audit".into(), "daemon".into()],
    }
}

fn program_available(env_name: &str, program: &str) -> bool {
    match std::env::var(env_name) {
        Ok(v) if v == "none" || v.is_empty() => false,
        Ok(v) => Path::new(&v).is_file() || tester::find_program(&v).is_some(),
        Err(_) => tester::find_program(program).is_some(),
    }
}

fn program_path(env_name: &str, program: &str) -> String {
    match std::env::var(env_name) {
        Ok(v) if !v.is_empty() && v != "none" => v,
        _ => program.to_string(),
    }
}

/// Instaluje harmonogram (--apply): zapisuje stan i backend.
/// ZLOM cron: woła `zlom cron add ...`. systemd: pisze unit+timer
/// do ~/.config/systemd/user i `systemctl --user enable --now`.
/// Daemon: tylko stan + instrukcja. Błąd backendu nie kasuje
/// stanu — raportuje wprost, co się nie udało.
pub fn apply_schedule(
    home: &Path,
    every: Every,
    scope: &Scope,
    notify: bool,
) -> Result<(Schedule, SchedulePlan, String), String> {
    let plan = plan_schedule(every, scope, notify);
    let now = now_secs();
    let mut sched = load_schedule(home);
    sched.enabled = true;
    sched.every = every;
    sched.scope = scope.code();
    sched.notify = notify;
    sched.backend = plan.backend.clone();
    if sched.next_run == 0 || sched.next_run < now {
        sched.next_run = now + every.secs();
    }
    save_schedule(home, &sched)?;

    let detail = match plan.backend.as_str() {
        "zlom-cron" => {
            let zlom = program_path("ZLOM_AI_ZLOM", "zlom");
            let spec = tester::CmdSpec {
                program: zlom,
                args: plan.command[1..].to_vec(),
                cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                envs: tester::offline_envs(),
            };
            match tester::run_spec_timeout(&spec, Duration::from_secs(30)) {
                Ok(out) if out.success => format!(
                    "wpis ZLOM cron dodany: {}",
                    out.stdout.trim().lines().next().unwrap_or("ok")
                ),
                Ok(out) => format!(
                    "UWAGA: zlom cron add zwrócił błąd: {} {}",
                    out.stdout.trim(),
                    out.stderr.trim()
                ),
                Err(e) => format!("UWAGA: nie udało się dodać wpisu ZLOM cron: {e}"),
            }
        }
        "systemd-user" => {
            let unit_dir = systemd_user_dir();
            let service = format!(
                "[Unit]\nDescription=zlom-ai audit {}\n\n[Service]\nType=oneshot\nExecStart={} audit {}{}\n",
                scope.code(),
                zlom_ai_exe(),
                scope.code(),
                if notify { " --notify" } else { "" }
            );
            let timer = format!(
                "[Unit]\nDescription=zlom-ai audit co {}\n\n[Timer]\nOnCalendar={}\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n",
                every.code(),
                every.systemd_calendar()
            );
            let write = (|| -> Result<(), String> {
                std::fs::create_dir_all(&unit_dir)
                    .map_err(|e| format!("{}: {e}", unit_dir.display()))?;
                std::fs::write(unit_dir.join("zlom-ai-audit.service"), service)
                    .map_err(|e| e.to_string())?;
                std::fs::write(unit_dir.join("zlom-ai-audit.timer"), timer)
                    .map_err(|e| e.to_string())?;
                Ok(())
            })();
            match write {
                Ok(()) => {
                    let systemctl = program_path("ZLOM_AI_SYSTEMCTL", "systemctl");
                    let spec = tester::CmdSpec {
                        program: systemctl,
                        args: vec!["--user".into(), "daemon-reload".into()],
                        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                        envs: tester::offline_envs(),
                    };
                    let _ = tester::run_spec_timeout(&spec, Duration::from_secs(30));
                    let spec = tester::CmdSpec {
                        program: program_path("ZLOM_AI_SYSTEMCTL", "systemctl"),
                        args: plan.command[1..].to_vec(),
                        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                        envs: tester::offline_envs(),
                    };
                    match tester::run_spec_timeout(&spec, Duration::from_secs(30)) {
                        Ok(out) if out.success => {
                            "systemd user timer włączony (zlom-ai-audit.timer)".into()
                        }
                        Ok(out) => format!(
                            "UWAGA: unity zapisane, systemctl enable zwrócił błąd: {} {}",
                            out.stdout.trim(),
                            out.stderr.trim()
                        ),
                        Err(e) => format!("UWAGA: unity zapisane, systemctl niedostępny: {e}"),
                    }
                }
                Err(e) => format!("UWAGA: nie zapisałem unitów systemd: {e}"),
            }
        }
        _ => "harmonogram zapisany; uruchom daemon: zlom-ai audit daemon".into(),
    };
    Ok((sched, plan, detail))
}

fn systemd_user_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("ZLOM_AI_SYSTEMD_USER_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config/systemd/user")
}

fn zlom_ai_exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "zlom-ai".into())
}

/// Wyłącza harmonogram: stan off + próba usunięcia wpisu backendu
/// (zlom cron remove / systemctl disable). Błędy backendu są
/// raportowane, stan i tak ląduje jako wyłączony.
pub fn disable_schedule(home: &Path) -> Result<String, String> {
    let mut sched = load_schedule(home);
    let backend = sched.backend.clone();
    sched.enabled = false;
    sched.next_run = 0;
    save_schedule(home, &sched)?;
    let detail = match backend.as_str() {
        "zlom-cron" if program_available("ZLOM_AI_ZLOM", "zlom") => {
            let spec = tester::CmdSpec {
                program: program_path("ZLOM_AI_ZLOM", "zlom"),
                args: vec!["cron".into(), "remove".into(), "zlom-ai-audit".into()],
                cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                envs: tester::offline_envs(),
            };
            match tester::run_spec_timeout(&spec, Duration::from_secs(30)) {
                Ok(out) if out.success => "wpis ZLOM cron usunięty".into(),
                _ => "stan wyłączony; wpis ZLOM cron usuń ręcznie: zlom cron remove zlom-ai-audit"
                    .into(),
            }
        }
        "systemd-user" if program_available("ZLOM_AI_SYSTEMCTL", "systemctl") => {
            let spec = tester::CmdSpec {
                program: program_path("ZLOM_AI_SYSTEMCTL", "systemctl"),
                args: vec![
                    "--user".into(),
                    "disable".into(),
                    "--now".into(),
                    "zlom-ai-audit.timer".into(),
                ],
                cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                envs: tester::offline_envs(),
            };
            match tester::run_spec_timeout(&spec, Duration::from_secs(30)) {
                Ok(out) if out.success => "systemd user timer wyłączony".into(),
                _ => "stan wyłączony; timer wyłącz ręcznie: systemctl --user disable --now zlom-ai-audit.timer".into(),
            }
        }
        _ => "harmonogram wyłączony".into(),
    };
    Ok(detail)
}

pub fn format_schedule(sched: &Schedule, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    if !sched.enabled {
        return if pl {
            "harmonogram audytu: WYŁĄCZONY (domyślnie; włącz: zlom-ai audit schedule --every daily --apply)".into()
        } else {
            "audit schedule: OFF (default; enable: zlom-ai audit schedule --every daily --apply)"
                .into()
        };
    }
    let missed = missed_runs(sched, now_secs());
    format!(
        "{}: co {}, zakres {}, backend {}, powiadomienia {}, ostatni bieg {}, następny {}, ostatni werdykt {}{}",
        if pl { "harmonogram audytu" } else { "audit schedule" },
        sched.every.code(),
        sched.scope,
        sched.backend,
        if sched.notify { "on" } else { "off" },
        if sched.last_run == 0 {
            "-".into()
        } else {
            sched.last_run.to_string()
        },
        if sched.next_run == 0 {
            "-".into()
        } else {
            sched.next_run.to_string()
        },
        if sched.last_verdict.is_empty() {
            "-"
        } else {
            &sched.last_verdict
        },
        if missed > 0 {
            format!(
                "; {}: {missed} (daemon/cron nie działał)",
                if pl { "pominięte biegi" } else { "missed runs" }
            )
        } else {
            String::new()
        }
    )
}

// ---------------------------------------------------------- powiadomienia

/// Czy powiadomić: tylko opt-in i tylko porażka albo zmiana
/// werdyktu (bez spamu przy OK).
pub fn should_notify(notify: bool, verdict: AuditVerdict, previous: Option<AuditVerdict>) -> bool {
    if !notify {
        return false;
    }
    if verdict.rank() >= AuditVerdict::Fail.rank() {
        return true;
    }
    match previous {
        Some(prev) => prev != verdict && verdict != AuditVerdict::Ok,
        None => verdict != AuditVerdict::Ok,
    }
}

/// Powiadomienie: dzwonek terminala + notify-send /
/// termux-notification, gdy dostępne (env ZLOM_AI_NOTIFY_CMD
/// podstawia fake w testach). Zwraca opis użytego kanału.
pub fn notify(report: &AuditReport, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let title = format!("zlom-ai audit: {}", report.verdict.code());
    let body = format!(
        "{} {}: {}",
        if pl { "audyt" } else { "audit" },
        report.scope,
        report
            .problems()
            .iter()
            .map(|e| format!("{}={}", e.name, e.verdict))
            .collect::<Vec<_>>()
            .join(", ")
    );
    // Dzwonek tylko na terminal (stderr), bez spamu w logach.
    eprint!("\x07");
    if let Ok(cmd) = std::env::var("ZLOM_AI_NOTIFY_CMD") {
        if !cmd.is_empty() && cmd != "none" {
            let spec = tester::CmdSpec {
                program: cmd.clone(),
                args: vec![title, body],
                cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                envs: tester::offline_envs(),
            };
            return match tester::run_spec_timeout(&spec, Duration::from_secs(10)) {
                Ok(_) => format!("powiadomienie przez {cmd}"),
                Err(e) => format!("dzwonek; {cmd} niedostępny: {e}"),
            };
        }
        return "dzwonek".into();
    }
    for (program, args) in [
        (
            "termux-notification",
            vec!["--title", &title, "--content", &body],
        ),
        ("notify-send", vec![&title, &body]),
    ] {
        if tester::find_program(program).is_some() {
            let spec = tester::CmdSpec {
                program: program.into(),
                args: args.iter().map(|s| s.to_string()).collect(),
                cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                envs: tester::offline_envs(),
            };
            if tester::run_spec_timeout(&spec, Duration::from_secs(10)).is_ok() {
                return format!("powiadomienie przez {program}");
            }
        }
    }
    "dzwonek (brak notify-send/termux-notification)".into()
}

// ---------------------------------------------------------- daemon

/// Lock jednej instancji daemona (`~/.zlom-ai/audit-daemon.lock`).
/// Zwraca ścieżkę locka; Drop kasuje plik. Stary lock po martwym
/// procesie (pid nie żyje) jest przejmowany.
pub struct DaemonLock {
    path: PathBuf,
}

impl Drop for DaemonLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn acquire_daemon_lock(home: &Path) -> Result<DaemonLock, String> {
    learning::ensure_private_dir(home)?;
    let path = home.join("audit-daemon.lock");
    for _ in 0..2 {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut file) => {
                use std::io::Write as _;
                let _ = writeln!(file, "{}", std::process::id());
                return Ok(DaemonLock { path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let pid: u32 = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| t.trim().parse().ok())
                    .unwrap_or(0);
                if pid != 0 && pid_alive(pid) {
                    return Err(format!(
                        "daemon audytu już działa (pid {pid}, lock {})",
                        path.display()
                    ));
                }
                // Martwy właściciel: przejmij lock.
                let _ = std::fs::remove_file(&path);
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err("nie udało się przejąć locka daemona audytu".into())
}

fn pid_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    #[cfg(unix)]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Jeden bieg daemona: audyt zakresu z harmonogramu (albo `all`,
/// gdy harmonogram wyłączony — daemon uruchomiony ręcznie to
/// świadoma zgoda), aktualizacja stanu, powiadomienie opt-in,
/// log z rotacją. Zwraca raport i opis pominiętych biegów.
pub fn daemon_once(
    home: &Path,
    root: &Path,
    lang: Lang,
    notify_flag: bool,
) -> Result<(AuditReport, String), String> {
    let mut sched = load_schedule(home);
    let now = now_secs();
    let missed = missed_runs(&sched, now);
    let scope = Scope::parse(&sched.scope).unwrap_or(Scope::All);
    let prev = AuditVerdict::parse(&sched.last_verdict);
    let report = run_audit(&scope, root, home, lang, true);
    sched.last_run = report.ts;
    sched.next_run = report.ts + sched.every.secs();
    sched.last_verdict = report.verdict.code().to_string();
    if missed > 0 {
        sched.missed += missed;
    }
    if !sched.enabled {
        // Ręczny daemon bez harmonogramu: stan zapisujemy, ale
        // enabled zostaje false (consent na cron/systemd osobno).
        sched.backend = "daemon".into();
    }
    save_schedule(home, &sched)?;
    let mut notes = Vec::new();
    if missed > 0 {
        notes.push(format!(
            "pominięte biegi: {missed} (daemon/cron nie działał w terminie)"
        ));
    }
    if should_notify(notify_flag || sched.notify, report.verdict, prev) {
        notes.push(notify(&report, lang));
    }
    append_daemon_log(
        home,
        &format!(
            "{} audit {} verdict {} skipped {} missed {}\n",
            report.ts,
            report.scope,
            report.verdict.code(),
            report.skipped(),
            missed
        ),
    );
    Ok((report, notes.join("; ")))
}

fn append_daemon_log(home: &Path, line: &str) {
    let path = home.join("audit-daemon.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 256 * 1024 {
            let rotated = home.join("audit-daemon.log.1");
            let _ = std::fs::rename(&path, &rotated);
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    if let Ok(mut file) = opts.open(&path) {
        use std::io::Write as _;
        let _ = file.write_all(line.as_bytes());
    }
}

/// Pętla daemona: audyt co `interval` sekund (domyślnie interwał
/// harmonogramu), lock jednej instancji, log z rotacją.
/// `--once` robi jeden bieg i kończy (testy/cron ręczny).
pub fn daemon(
    home: &Path,
    root: &Path,
    lang: Lang,
    interval: Option<u64>,
    once: bool,
    notify_flag: bool,
) -> Result<i32, String> {
    let _lock = acquire_daemon_lock(home)?;
    loop {
        let (report, notes) = daemon_once(home, root, lang, notify_flag)?;
        println!("{}", format_report(&report, lang));
        if !notes.is_empty() {
            println!("    {notes}");
        }
        if once {
            return Ok(report.verdict.exit_code());
        }
        let sched = load_schedule(home);
        let sleep_secs = interval
            .filter(|s| *s > 0)
            .unwrap_or_else(|| sched.every.secs())
            .max(5);
        std::thread::sleep(Duration::from_secs(sleep_secs));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, verdict: &str) -> AuditEntry {
        AuditEntry {
            name: name.into(),
            verdict: verdict.into(),
            success: matches!(verdict, "OK" | "SKIP"),
            skipped: verdict == "SKIP",
            passed: 1,
            failed: 0,
            duration_ms: 1,
            detail: String::new(),
        }
    }

    #[test]
    fn verdict_skip_is_not_failure() {
        let entries = vec![
            entry("zlom", "OK"),
            entry("auditd", "SKIP"),
            entry("wazuh", "SKIP"),
        ];
        assert_eq!(combined_verdict(&entries), AuditVerdict::Ok);
        let entries = vec![entry("clamav", "INFECTED"), entry("zlom", "OK")];
        assert_eq!(combined_verdict(&entries), AuditVerdict::Critical);
        let entries = vec![entry("opendkim", "WARN"), entry("cx80", "FAIL")];
        assert_eq!(combined_verdict(&entries), AuditVerdict::Fail);
        let entries = vec![entry("opendkim", "WARN")];
        assert_eq!(combined_verdict(&entries), AuditVerdict::Warn);
    }

    #[test]
    fn trend_better_worse_same_first() {
        assert_eq!(trend(AuditVerdict::Ok, None), Trend::First);
        assert_eq!(
            trend(AuditVerdict::Ok, Some(AuditVerdict::Warn)),
            Trend::Better
        );
        assert_eq!(
            trend(AuditVerdict::Fail, Some(AuditVerdict::Ok)),
            Trend::Worse
        );
        assert_eq!(
            trend(AuditVerdict::Warn, Some(AuditVerdict::Warn)),
            Trend::Same
        );
    }

    #[test]
    fn scope_parse_and_modules() {
        assert_eq!(Scope::parse("all").unwrap(), Scope::All);
        assert_eq!(Scope::parse("security").unwrap(), Scope::Security);
        assert!(Scope::parse("nie-ma").is_err());
        let (security, _) = scope_modules(&Scope::Security, false);
        assert_eq!(
            security,
            vec!["clamav", "auditd", "wazuh", "opendkim", "meth"]
        );
        let (modules, _) = scope_modules(&Scope::Modules, false);
        assert_eq!(modules.len(), 12);
        let (all, source) = scope_modules(&Scope::All, false);
        assert_eq!(all.len(), 17);
        assert_eq!(source, "builtin");
    }

    #[test]
    fn missed_runs_counted() {
        let mut sched = Schedule {
            enabled: true,
            every: Every::Hours6,
            next_run: 1000,
            ..Schedule::default()
        };
        assert_eq!(missed_runs(&sched, 999), 0);
        assert_eq!(missed_runs(&sched, 1000), 1);
        assert_eq!(missed_runs(&sched, 1000 + 13 * 3600), 3);
        sched.enabled = false;
        assert_eq!(missed_runs(&sched, 1000 + 13 * 3600), 0);
    }

    #[test]
    fn notify_only_on_failure_or_change() {
        assert!(!should_notify(false, AuditVerdict::Critical, None));
        assert!(!should_notify(
            true,
            AuditVerdict::Ok,
            Some(AuditVerdict::Ok)
        ));
        assert!(!should_notify(
            true,
            AuditVerdict::Ok,
            Some(AuditVerdict::Warn)
        ));
        assert!(should_notify(
            true,
            AuditVerdict::Fail,
            Some(AuditVerdict::Fail)
        ));
        assert!(should_notify(
            true,
            AuditVerdict::Warn,
            Some(AuditVerdict::Ok)
        ));
        assert!(!should_notify(
            true,
            AuditVerdict::Warn,
            Some(AuditVerdict::Warn)
        ));
    }

    #[test]
    fn every_parse() {
        assert_eq!(Every::parse("6h").unwrap().secs(), 21600);
        assert_eq!(Every::parse("daily").unwrap().cron_every(), "1d");
        assert!(Every::parse("5m").is_err());
    }
}
