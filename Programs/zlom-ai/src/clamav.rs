//! ClamAV w aplikacji testującej zlom-ai: skan antywirusowy
//! offline lokalną bazą sygnatur.
//!
//! Zasady: zero sieci (nigdy `freshclam` — aktualizacja bazy to
//! osobna, świadoma komenda użytkownika poza zlom-ai), domyślnie
//! tylko raport (nic nie kasuje i nie rusza plików), kwarantanna
//! wyłącznie po jawnym `--quarantine KATALOG`. Brak `clamscan`
//! to werdykt SKIP z podpowiedzią instalacji, nie porażka.
//!
//! Kody wyjścia zlom-ai dla skanu: OK=0, INFECTED=1, ERROR=2,
//! SKIP=3 (odróżnialny od infekcji). Kody clamscan 0/1/2 mapują
//! się na OK/INFECTED/ERROR.

use crate::config::Lang;
use crate::learning;
use crate::ollama::json_escape;
use crate::tester::{self, CmdSpec};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const MAX_FILES: usize = 10_000;
pub const MAX_DEPTH: usize = 12;
const CHUNK: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Infected,
    Error,
    Skip,
}

impl Verdict {
    pub fn code(self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::Infected => "INFECTED",
            Verdict::Error => "ERROR",
            Verdict::Skip => "SKIP",
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Verdict::Ok => 0,
            Verdict::Infected => 1,
            Verdict::Error => 2,
            Verdict::Skip => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub path: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuarantineEntry {
    pub original: String,
    pub signature: String,
    pub destination: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanReport {
    pub verdict: Verdict,
    pub target: PathBuf,
    pub recursive: bool,
    pub clamscan: Option<PathBuf>,
    pub db_age_days: Option<i64>,
    pub files_collected: usize,
    pub scanned_files: Option<usize>,
    pub infected: Vec<Finding>,
    pub errors: usize,
    pub duration_ms: u128,
    pub message: Option<String>,
    pub quarantined: Vec<QuarantineEntry>,
}

pub fn install_hint(lang: Lang) -> &'static str {
    match lang {
        Lang::Pl => "clamscan niedostępny — zainstaluj ClamAV (Termux: pkg install clamav, potem raz online: freshclam; Debian: apt install clamav, potem freshclam) i ponów skan; sam skan działa potem offline",
        Lang::En => "clamscan not available — install ClamAV (Termux: pkg install clamav, then once online: freshclam; Debian: apt install clamav, then freshclam) and retry; the scan itself then works offline",
    }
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

/// Wykrywanie clamscan: env ZLOM_AI_CLAMSCAN, potem PATH,
/// $PREFIX/bin i cache RDZA (tester::find_program).
/// Env ustawiony na nieistniejącą ścieżkę = brak (SKIP),
/// bez cichego fallbacku na inny clamscan.
pub fn find_clamscan() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("ZLOM_AI_CLAMSCAN") {
        let path = PathBuf::from(path);
        return if is_executable(&path) {
            Some(path)
        } else {
            None
        };
    }
    tester::find_program("clamscan")
}

fn db_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(dir) = std::env::var("ZLOM_AI_CLAMAV_DB") {
        dirs.push(PathBuf::from(dir));
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        dirs.push(PathBuf::from(&prefix).join("share/clamav"));
        dirs.push(PathBuf::from(prefix).join("var/lib/clamav"));
    }
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".clamav"));
    }
    dirs.push(PathBuf::from("/var/lib/clamav"));
    dirs.push(PathBuf::from("/usr/share/clamav"));
    dirs
}

/// Wiek najnowszej bazy sygnatur (main/daily/bytecode .cvd/.cld)
/// w dniach, jeśli da się ją znaleźć. Tylko odczyt mtime —
/// zlom-ai bazy nie aktualizuje (freshclam robi użytkownik).
pub fn database_age_days() -> Option<i64> {
    let now = std::time::SystemTime::now();
    let mut newest: Option<std::time::SystemTime> = None;
    for dir in db_dirs() {
        for name in [
            "main.cvd",
            "main.cld",
            "daily.cvd",
            "daily.cld",
            "bytecode.cvd",
            "bytecode.cld",
        ] {
            if let Ok(meta) = std::fs::metadata(dir.join(name)) {
                if let Ok(modified) = meta.modified() {
                    if newest.map(|n| modified > n).unwrap_or(true) {
                        newest = Some(modified);
                    }
                }
            }
        }
    }
    newest.map(|modified| {
        now.duration_since(modified)
            .map(|d| (d.as_secs() / 86_400) as i64)
            .unwrap_or(0)
    })
}

/// Zbiera pliki do skanu: plik albo katalog (rekurencyjnie,
/// bez target/.git, bez podążania za symlinkami, limity
/// liczby plików i głębokości).
pub fn collect_files(target: &Path, recursive: bool) -> Result<Vec<PathBuf>, String> {
    let meta =
        std::fs::symlink_metadata(target).map_err(|e| format!("{}: {e}", target.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{}: symlink — nie podążam za symlinkami przy skanie",
            target.display()
        ));
    }
    if meta.is_file() {
        return Ok(vec![target.to_path_buf()]);
    }
    if !meta.is_dir() {
        return Err(format!("{}: nie plik ani katalog", target.display()));
    }
    let mut files = Vec::new();
    collect_dir(target, recursive, 0, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_dir(
    dir: &Path,
    recursive: bool,
    depth: usize,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "{}: za głębokie drzewo (limit {MAX_DEPTH})",
            dir.display()
        ));
    }
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == "target" || name == ".git" {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if recursive {
                collect_dir(&path, recursive, depth + 1, files)?;
            }
        } else if meta.is_file() {
            files.push(path);
            if files.len() > MAX_FILES {
                return Err(format!(
                    "za dużo plików do skanu (limit {MAX_FILES}); zawęź ścieżkę"
                ));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedScan {
    pub findings: Vec<Finding>,
    pub scanned_files: Option<usize>,
    pub infected_files: Option<usize>,
    pub errors: usize,
}

/// Parser wyjścia clamscan: linie `<ścieżka>: <sygnatura> FOUND`
/// oraz podsumowanie `Scanned files:` / `Infected files:` /
/// `Total errors:`.
pub fn parse_clamscan_output(text: &str) -> ParsedScan {
    let mut parsed = ParsedScan::default();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_suffix(" FOUND") {
            if let Some((path, signature)) = rest.rsplit_once(": ") {
                parsed.findings.push(Finding {
                    path: path.to_string(),
                    signature: signature.to_string(),
                });
                continue;
            }
        }
        for (label, slot) in [
            ("Scanned files:", &mut parsed.scanned_files),
            ("Infected files:", &mut parsed.infected_files),
        ] {
            if let Some(rest) = line.strip_prefix(label) {
                *slot = rest.trim().parse::<usize>().ok();
            }
        }
        if let Some(rest) = line.strip_prefix("Total errors:") {
            parsed.errors = rest.trim().parse::<usize>().unwrap_or(0);
        }
    }
    parsed
}

fn scan_root(target: &Path) -> PathBuf {
    if target.is_dir() {
        target.to_path_buf()
    } else {
        target
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// Przenosi wykryte pliki do kwarantanny (tylko na jawne
/// żądanie): katalog 0700, log z oryginalną ścieżką i sygnaturą,
/// bez nadpisywania, symlinki nie podążane, plik musi leżeć
/// wewnątrz skanowanego katalogu.
pub fn quarantine(
    findings: &[Finding],
    root: &Path,
    quarantine_dir: &Path,
) -> Vec<QuarantineEntry> {
    let mut entries = Vec::new();
    if let Err(e) = learning::ensure_private_dir(quarantine_dir) {
        return findings
            .iter()
            .map(|f| QuarantineEntry {
                original: f.path.clone(),
                signature: f.signature.clone(),
                destination: None,
                error: Some(e.clone()),
            })
            .collect();
    }
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    for finding in findings {
        let entry = quarantine_one(finding, &canonical_root, quarantine_dir);
        entries.push(entry);
    }
    let log_path = quarantine_dir.join("quarantine.log");
    let mut log = String::new();
    for entry in &entries {
        log.push_str(&format!(
            "{} | {} | {} | {}\n",
            entry.original,
            entry.signature,
            entry.destination.as_deref().unwrap_or("-"),
            entry.error.as_deref().unwrap_or("ok")
        ));
    }
    append_log(&log_path, &learning::redact_secrets(&log));
    entries
}

fn append_log(path: &Path, text: &str) {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if let Ok(mut file) = options.open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

fn quarantine_one(finding: &Finding, root: &Path, quarantine_dir: &Path) -> QuarantineEntry {
    let fail = |error: String| QuarantineEntry {
        original: finding.path.clone(),
        signature: finding.signature.clone(),
        destination: None,
        error: Some(error),
    };
    let path = PathBuf::from(&finding.path);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) => return fail(format!("{e}")),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return fail("nie zwykły plik (symlink/katalog) — nie przenoszę".into());
    }
    let canonical = match path.canonicalize() {
        Ok(p) => p,
        Err(e) => return fail(format!("{e}")),
    };
    if !canonical.starts_with(root) {
        return fail("plik poza skanowanym katalogiem — nie przenoszę".into());
    }
    let relative = canonical.strip_prefix(root).unwrap_or(&canonical);
    let flat = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("__");
    let flat = if flat.is_empty() {
        "plik".to_string()
    } else {
        flat
    };
    let mut destination = quarantine_dir.join(&flat);
    let mut suffix = 1;
    while destination.exists() {
        destination = quarantine_dir.join(format!("{flat}.{suffix}"));
        suffix += 1;
    }
    let moved = std::fs::rename(&canonical, &destination).or_else(|_| {
        std::fs::copy(&canonical, &destination).and_then(|_| std::fs::remove_file(&canonical))
    });
    match moved {
        Ok(()) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&destination, std::fs::Permissions::from_mode(0o600));
            }
            QuarantineEntry {
                original: finding.path.clone(),
                signature: finding.signature.clone(),
                destination: Some(destination.to_string_lossy().into_owned()),
                error: None,
            }
        }
        Err(e) => fail(format!("{e}")),
    }
}

/// Skanuje ścieżkę ClamAV offline. `home` = katalog zlom-ai do
/// raportu i epizodu samonauki (None = bez zapisu, np. testy
/// jednostkowe parsera). Domyślnie tylko raport; kwarantanna
/// wyłącznie gdy `quarantine_dir` jest Some.
pub fn scan_path(
    target: &Path,
    recursive: bool,
    quarantine_dir: Option<&Path>,
    home: Option<&Path>,
    lang: Lang,
) -> ScanReport {
    let started = Instant::now();
    let pl = lang == Lang::Pl;
    let mut report = ScanReport {
        verdict: Verdict::Skip,
        target: target.to_path_buf(),
        recursive,
        clamscan: find_clamscan(),
        db_age_days: database_age_days(),
        files_collected: 0,
        scanned_files: None,
        infected: Vec::new(),
        errors: 0,
        duration_ms: 0,
        message: None,
        quarantined: Vec::new(),
    };
    let Some(clamscan) = report.clamscan.clone() else {
        report.message = Some(install_hint(lang).to_string());
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    };
    let files = match collect_files(target, recursive) {
        Ok(files) => files,
        Err(e) => {
            report.verdict = Verdict::Error;
            report.message = Some(e);
            report.duration_ms = started.elapsed().as_millis();
            finish(&report, home);
            return report;
        }
    };
    report.files_collected = files.len();
    if files.is_empty() {
        report.verdict = Verdict::Ok;
        report.scanned_files = Some(0);
        report.message = Some(if pl {
            "brak plików do skanu (target/.git pomijane)".into()
        } else {
            "no files to scan (target/.git skipped)".into()
        });
        report.duration_ms = started.elapsed().as_millis();
        finish(&report, home);
        return report;
    }
    let cwd = scan_root(target);
    let mut worst_code = 0;
    let mut scanned_total = 0usize;
    let mut scanned_known = false;
    for chunk in files.chunks(CHUNK) {
        let mut args = vec![
            "--infected".to_string(),
            "--max-filesize=100M".to_string(),
            "--max-scansize=400M".to_string(),
        ];
        args.extend(chunk.iter().map(|p| p.to_string_lossy().into_owned()));
        let spec = CmdSpec {
            program: clamscan.to_string_lossy().into_owned(),
            args,
            cwd: cwd.clone(),
            envs: tester::offline_envs(),
        };
        match tester::run_spec(&spec) {
            Ok(output) => {
                let parsed =
                    parse_clamscan_output(&format!("{}\n{}", output.stdout, output.stderr));
                report.infected.extend(parsed.findings);
                report.errors += parsed.errors;
                if let Some(scanned) = parsed.scanned_files {
                    scanned_total += scanned;
                    scanned_known = true;
                }
                let code = output.code.unwrap_or(2);
                if code != 0 && (worst_code == 0 || code == 2) {
                    worst_code = code;
                }
                if code == 2 && report.message.is_none() {
                    let tail: Vec<&str> = output
                        .stderr
                        .lines()
                        .chain(output.stdout.lines())
                        .filter(|l| !l.trim().is_empty())
                        .take(3)
                        .collect();
                    if !tail.is_empty() {
                        report.message = Some(learning::redact_secrets(&tail.join(" | ")));
                    }
                }
            }
            Err(e) => {
                report.verdict = Verdict::Error;
                report.message = Some(e);
                report.duration_ms = started.elapsed().as_millis();
                finish(&report, home);
                return report;
            }
        }
    }
    report.scanned_files = if scanned_known {
        Some(scanned_total)
    } else {
        Some(report.files_collected)
    };
    report.verdict = match worst_code {
        0 if report.infected.is_empty() => Verdict::Ok,
        0 | 1 => Verdict::Infected,
        _ => Verdict::Error,
    };
    if let Some(dir) = quarantine_dir {
        if !report.infected.is_empty() {
            report.quarantined = quarantine(&report.infected, &cwd, dir);
        }
    }
    report.duration_ms = started.elapsed().as_millis();
    finish(&report, home);
    report
}

fn finish(report: &ScanReport, home: Option<&Path>) {
    let Some(home) = home else { return };
    let _ = save_report(home, report);
    if report.verdict != Verdict::Skip {
        let signatures: Vec<&str> = report
            .infected
            .iter()
            .map(|f| f.signature.as_str())
            .collect();
        let _ = learning::record_episode(
            home,
            "clamav",
            &format!(
                "clamav scan files={} infected={} signatures={}",
                report.files_collected,
                report.infected.len(),
                signatures.join(",")
            ),
            "clamav:scan",
            report.verdict == Verdict::Ok,
            "clamav",
        );
    }
}

pub fn save_report(home: &Path, report: &ScanReport) -> Result<PathBuf, String> {
    let dir = home.join("tests");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("clamav-report-{ts}-{}.rdza", std::process::id()));
    let text = format!(
        "# zlom-ai clamav report {ts}\n{}\n",
        format_report(report, Lang::Pl)
    );
    learning::write_private(&path, &learning::redact_secrets(&text))?;
    learning::write_private(
        &dir.join("last.rdza"),
        &format!("{}\n", path.to_string_lossy()),
    )?;
    Ok(path)
}

pub fn format_report(report: &ScanReport, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = vec![format!(
        "[{}] ClamAV {}: {} {}, {} {}, {:.1} s",
        report.verdict.code(),
        report.target.display(),
        report.scanned_files.unwrap_or(report.files_collected),
        if pl {
            "plików przeskanowano"
        } else {
            "files scanned"
        },
        report.infected.len(),
        if pl { "wykryć" } else { "detections" },
        report.duration_ms as f64 / 1000.0
    )];
    if let Some(clamscan) = &report.clamscan {
        lines.push(format!(
            "    clamscan: {}{}",
            clamscan.display(),
            match report.db_age_days {
                Some(days) => format!(
                    ", {}: {days} {} (offline; {}: freshclam)",
                    if pl {
                        "baza sygnatur"
                    } else {
                        "signature database"
                    },
                    if pl { "dni" } else { "days old" },
                    if pl {
                        "aktualizacja ręcznie"
                    } else {
                        "update manually"
                    }
                ),
                None => format!(
                    ", {}",
                    if pl {
                        "bazy sygnatur nie znaleziono (freshclam ręcznie, online)"
                    } else {
                        "signature database not found (run freshclam manually, online)"
                    }
                ),
            }
        ));
    }
    for finding in &report.infected {
        lines.push(format!("    FOUND {}: {}", finding.path, finding.signature));
    }
    for entry in &report.quarantined {
        match (&entry.destination, &entry.error) {
            (Some(destination), _) => lines.push(format!(
                "    {}: {} -> {}",
                if pl { "kwarantanna" } else { "quarantine" },
                entry.original,
                destination
            )),
            (None, Some(error)) => lines.push(format!(
                "    {}: {} — {error}",
                if pl {
                    "kwarantanna nieudana"
                } else {
                    "quarantine failed"
                },
                entry.original
            )),
            _ => {}
        }
    }
    if report.errors > 0 {
        lines.push(format!(
            "    {}: {}",
            if pl { "błędy skanu" } else { "scan errors" },
            report.errors
        ));
    }
    if let Some(message) = &report.message {
        lines.push(format!("    {message}"));
    }
    if report.verdict == Verdict::Infected && report.quarantined.is_empty() {
        lines.push(if pl {
            "    nic nie ruszyłem; kwarantanna dopiero świadomie: zlom-ai test clamav <sciezka> --quarantine KATALOG".into()
        } else {
            "    nothing was touched; quarantine only explicitly: zlom-ai test clamav <path> --quarantine DIR".into()
        });
    }
    lines.join("\n")
}

pub fn report_json(report: &ScanReport) -> String {
    let infected: Vec<String> = report
        .infected
        .iter()
        .map(|f| {
            format!(
                "{{\"path\":\"{}\",\"signature\":\"{}\"}}",
                json_escape(&f.path),
                json_escape(&f.signature)
            )
        })
        .collect();
    let quarantined: Vec<String> = report
        .quarantined
        .iter()
        .map(|e| {
            format!(
                "{{\"original\":\"{}\",\"signature\":\"{}\",\"destination\":{},\"error\":{}}}",
                json_escape(&e.original),
                json_escape(&e.signature),
                e.destination
                    .as_ref()
                    .map(|d| format!("\"{}\"", json_escape(d)))
                    .unwrap_or_else(|| "null".into()),
                e.error
                    .as_ref()
                    .map(|d| format!("\"{}\"", json_escape(d)))
                    .unwrap_or_else(|| "null".into())
            )
        })
        .collect();
    format!(
        "{{\"ok\":{},\"verdict\":\"{}\",\"exit_code\":{},\"target\":\"{}\",\"recursive\":{},\"clamscan\":{},\"db_age_days\":{},\"files_collected\":{},\"scanned_files\":{},\"infected\":[{}],\"errors\":{},\"duration_ms\":{},\"message\":{},\"quarantined\":[{}]}}",
        report.verdict == Verdict::Ok,
        report.verdict.code(),
        report.verdict.exit_code(),
        json_escape(&report.target.to_string_lossy()),
        report.recursive,
        report
            .clamscan
            .as_ref()
            .map(|p| format!("\"{}\"", json_escape(&p.to_string_lossy())))
            .unwrap_or_else(|| "null".into()),
        report
            .db_age_days
            .map(|d| d.to_string())
            .unwrap_or_else(|| "null".into()),
        report.files_collected,
        report
            .scanned_files
            .map(|n| n.to_string())
            .unwrap_or_else(|| "null".into()),
        infected.join(","),
        report.errors,
        report.duration_ms,
        report
            .message
            .as_ref()
            .map(|m| format!("\"{}\"", json_escape(m)))
            .unwrap_or_else(|| "null".into()),
        quarantined.join(",")
    )
}

/// Plik testowy EICAR składany z części w kodzie — gotowy plik
/// NIE leży w repo (żeby nie straszyć skanerów), powstaje tylko
/// w kopii roboczej aplikacji testowej.
pub fn eicar_bytes() -> Vec<u8> {
    let parts = [
        "X5O!P%@AP[4\\PZX54(P^)7CC)7}$",
        "EICAR-STANDARD-",
        "ANTIVIRUS-TEST-FILE!",
        "$H+H*",
    ];
    parts.concat().into_bytes()
}

pub fn write_eicar(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join("eicar.com.txt");
    std::fs::write(&path, eicar_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_clean_output() {
        let text = "\
----------- SCAN SUMMARY -----------
Known viruses: 8700000
Scanned directories: 1
Scanned files: 3
Infected files: 0
Total errors: 0
";
        let parsed = parse_clamscan_output(text);
        assert!(parsed.findings.is_empty());
        assert_eq!(parsed.scanned_files, Some(3));
        assert_eq!(parsed.infected_files, Some(0));
        assert_eq!(parsed.errors, 0);
    }

    #[test]
    fn parse_infected_output() {
        let text = "\
/tmp/work/eicar.com.txt: Win.Test.EICAR_HDB-1 FOUND
/tmp/work/zly plik.bin: Trojan.Generic-123 FOUND

----------- SCAN SUMMARY -----------
Scanned files: 5
Infected files: 2
Total errors: 1
";
        let parsed = parse_clamscan_output(text);
        assert_eq!(parsed.findings.len(), 2);
        assert_eq!(parsed.findings[0].signature, "Win.Test.EICAR_HDB-1");
        assert_eq!(parsed.findings[1].path, "/tmp/work/zly plik.bin");
        assert_eq!(parsed.scanned_files, Some(5));
        assert_eq!(parsed.errors, 1);
    }

    #[test]
    fn verdict_exit_codes_distinguish_skip() {
        assert_eq!(Verdict::Ok.exit_code(), 0);
        assert_eq!(Verdict::Infected.exit_code(), 1);
        assert_eq!(Verdict::Error.exit_code(), 2);
        assert_eq!(Verdict::Skip.exit_code(), 3);
    }

    #[test]
    fn eicar_assembled_from_parts() {
        let bytes = eicar_bytes();
        assert_eq!(bytes.len(), 68);
        assert!(bytes.starts_with(b"X5O!"));
        assert!(bytes.ends_with(b"$H+H*"));
    }

    #[test]
    fn collect_skips_target_and_git() {
        let dir = std::env::temp_dir().join(format!("zlom-ai-clam-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("target/debug")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("target/debug/x"), "x").unwrap();
        std::fs::write(dir.join(".git/config"), "x").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(dir.join("README.md"), "x").unwrap();
        let files = collect_files(&dir, true).unwrap();
        assert_eq!(files.len(), 2, "{files:?}");
        let flat = collect_files(&dir, false).unwrap();
        assert_eq!(flat.len(), 1, "{flat:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
