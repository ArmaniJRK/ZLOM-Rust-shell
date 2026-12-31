//! `cola watch`: obserwowanie plików projektu i ponowne uruchamianie
//! komendy (domyślnie `cola check`) po zmianie. Bez nowych crate'ów:
//! polling co `--interval` (domyślnie 500 ms) na sygnaturach plików
//! (rozmiar + mtime + hash treści dla plików do 8 MiB), więc edycja
//! w tej samej sekundzie też jest wykrywana. Katalogi builda/VCS
//! (`target`, `.git`, ...) są pomijane, żeby własny build nie
//! zapętlał watcha. Symlinkowane katalogi nie są śledzone (cykle).
//!
//! Rdzeń jest testowalny bez terminala: [`parse_watch_args`],
//! [`snapshot`], [`changed_paths`] i [`run_watch`] z wstrzykiwanym
//! runnerem komendy.

use std::{
    collections::BTreeMap,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// Katalogi nigdy nieobserwowane (build/VCS/zależności).
pub const IGNORED_DIRS: &[&str] = &[
    "target",
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "__pycache__",
    ".cola",
];

/// Limit plików w snapshocie: powyżej tego watch zgłasza błąd
/// zamiast po cichu obserwować tylko część projektu.
pub const MAX_WATCH_FILES: usize = 100_000;
/// Pliki do tego rozmiaru hashujemy treścią; większe tylko
/// rozmiar+mtime (hashowanie gigabajtów co pół sekundy nie ma sensu).
const MAX_HASH_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchOptions {
    /// Uruchom komendę raz i wyjdź z jej kodem (bez obserwowania).
    pub once: bool,
    pub interval: Duration,
    /// Komenda cola (np. `check`, `build`) albo — gdy zawiera spacje —
    /// komenda shella. Argumenty po `--` dopisywane są na końcu.
    pub command: String,
    pub extra_args: Vec<String>,
    /// Obserwowane ścieżki (względne do katalogu projektu); pusta
    /// lista = cały katalog projektu.
    pub paths: Vec<PathBuf>,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            once: false,
            interval: Duration::from_millis(500),
            command: "check".into(),
            extra_args: Vec::new(),
            paths: Vec::new(),
        }
    }
}

/// `--interval`: `500ms`, `2s`, `1.5s` albo goła liczba sekund.
/// Zakres 10 ms..=3600 s; zero/ujemne/śmieci to błąd, nie cichy default.
pub fn parse_interval(raw: &str) -> Result<Duration, String> {
    let raw = raw.trim();
    let duration =
        if let Some(ms) = raw.strip_suffix("ms") {
            let value: f64 = ms.trim().parse().map_err(|_| {
                format!("cola watch: invalid --interval '{raw}' (e.g. 500ms, 2s, 1)")
            })?;
            Duration::try_from_secs_f64(value / 1000.0)
        } else {
            let secs = raw.strip_suffix('s').unwrap_or(raw);
            let value: f64 = secs.trim().parse().map_err(|_| {
                format!("cola watch: invalid --interval '{raw}' (e.g. 500ms, 2s, 1)")
            })?;
            Duration::try_from_secs_f64(value)
        }
        .map_err(|_| format!("cola watch: invalid --interval '{raw}' (e.g. 500ms, 2s, 1)"))?;
    if duration < Duration::from_millis(10) || duration > Duration::from_secs(3600) {
        return Err(format!(
            "cola watch: --interval '{raw}' out of range (10ms..=3600s)"
        ));
    }
    Ok(duration)
}

/// Parsuje argumenty po `cola watch`. Nieznane opcje to błąd
/// (literówka nie może po cichu zmienić komendy), a wszystko po
/// `--` trafia do komendy bez zmian.
pub fn parse_watch_args(args: &[String]) -> Result<WatchOptions, String> {
    let mut opts = WatchOptions::default();
    let mut command_set = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let mut value_of = |name: &str| -> Result<String, String> {
            if let Some(value) = arg.strip_prefix(&format!("{name}=")) {
                if value.is_empty() {
                    return Err(format!("cola watch: {name} requires a value"));
                }
                return Ok(value.to_string());
            }
            i += 1;
            args.get(i)
                .filter(|value| !value.is_empty())
                .cloned()
                .ok_or_else(|| format!("cola watch: {name} requires a value"))
        };
        match arg.as_str() {
            "--" => {
                opts.extra_args.extend_from_slice(&args[i + 1..]);
                break;
            }
            "--once" => opts.once = true,
            "--interval" => opts.interval = parse_interval(&value_of("--interval")?)?,
            _ if arg.starts_with("--interval=") => {
                opts.interval = parse_interval(&value_of("--interval")?)?
            }
            "--command" | "-x" => {
                if command_set {
                    return Err("cola watch: --command given twice".into());
                }
                command_set = true;
                opts.command = value_of("--command")?;
            }
            _ if arg.starts_with("--command=") => {
                if command_set {
                    return Err("cola watch: --command given twice".into());
                }
                command_set = true;
                opts.command = value_of("--command")?;
            }
            "--path" => opts.paths.push(PathBuf::from(value_of("--path")?)),
            _ if arg.starts_with("--path=") => opts.paths.push(PathBuf::from(value_of("--path")?)),
            // Goła nazwa komendy cola: `cola watch build`.
            "check" | "build" | "test" | "run" | "clean" if !command_set => {
                command_set = true;
                opts.command = arg.clone();
            }
            other => {
                return Err(format!(
                    "cola watch: unknown option '{other}' (cola watch --help)"
                ))
            }
        }
        i += 1;
    }
    if opts.command.trim().is_empty() {
        return Err("cola watch: --command must not be empty".into());
    }
    Ok(opts)
}

/// Sygnatura pliku: rozmiar, mtime i (dla małych plików) hash treści.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub hash: Option<u64>,
}

pub type Snapshot = BTreeMap<PathBuf, FileStamp>;

fn stamp(path: &Path, meta: &fs::Metadata) -> FileStamp {
    let hash = if meta.is_file() && meta.len() <= MAX_HASH_BYTES {
        fs::read(path).ok().map(|bytes| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            bytes.hash(&mut hasher);
            hasher.finish()
        })
    } else {
        None
    };
    FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        hash,
    }
}

fn collect(path: &Path, out: &mut Snapshot) -> Result<(), String> {
    if out.len() > MAX_WATCH_FILES {
        return Err(format!(
            "cola watch: more than {MAX_WATCH_FILES} files; narrow it with --path"
        ));
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        // Plik zniknął między listowaniem a stat: snapshot bez niego,
        // następne porównanie zgłosi usunięcie.
        Err(_) => return Ok(()),
    };
    if meta.file_type().is_symlink() {
        // Sam link obserwujemy (zmiana celu = zmiana sygnatury),
        // ale nie schodzimy do katalogu docelowego (cykle).
        out.insert(path.to_path_buf(), stamp(path, &meta));
        return Ok(());
    }
    if meta.is_dir() {
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(_) => return Ok(()),
        };
        let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        children.sort();
        for child in children {
            if child.is_dir()
                && child
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| IGNORED_DIRS.contains(&name))
            {
                continue;
            }
            collect(&child, out)?;
        }
        return Ok(());
    }
    if meta.is_file() {
        out.insert(path.to_path_buf(), stamp(path, &meta));
    }
    Ok(())
}

/// Snapshot obserwowanych ścieżek (domyślnie cały `root`).
/// Ścieżki względne są rozwiązywane względem `root`; nieistniejąca
/// ścieżka z `--path` to błąd, nie pusta obserwacja.
pub fn snapshot(root: &Path, paths: &[PathBuf]) -> Result<Snapshot, String> {
    let mut out = Snapshot::new();
    if paths.is_empty() {
        collect(root, &mut out)?;
        return Ok(out);
    }
    for path in paths {
        let full = if path.is_absolute() {
            path.clone()
        } else {
            root.join(path)
        };
        if fs::symlink_metadata(&full).is_err() {
            return Err(format!(
                "cola watch: --path {} does not exist",
                path.display()
            ));
        }
        collect(&full, &mut out)?;
    }
    Ok(out)
}

/// Ścieżki dodane, usunięte albo zmienione między snapshotami.
pub fn changed_paths(old: &Snapshot, new: &Snapshot) -> Vec<PathBuf> {
    let mut changed = Vec::new();
    for (path, stamp) in new {
        if old.get(path) != Some(stamp) {
            changed.push(path.clone());
        }
    }
    for path in old.keys() {
        if !new.contains_key(path) {
            changed.push(path.clone());
        }
    }
    changed.sort();
    changed.dedup();
    changed
}

/// Pętla watcha z wstrzykiwanym runnerem (testowalna): komenda idzie
/// raz na starcie, potem po każdej ustabilizowanej zmianie plików
/// (debounce: czekamy, aż snapshot przestanie się zmieniać przez
/// jeden interwał, więc zapis kilku plików = jedno uruchomienie).
/// Błąd komendy nie kończy watcha. `max_runs` ogranicza liczbę
/// uruchomień (testy); `None` = do Ctrl-C. Zwraca kod ostatniego
/// uruchomienia; przy `--once` tylko jedno uruchomienie i wyjście.
pub fn run_watch<F>(
    root: &Path,
    opts: &WatchOptions,
    max_runs: Option<usize>,
    runner: &mut F,
) -> Result<i32, String>
where
    F: FnMut() -> Result<i32, String>,
{
    let mut baseline = snapshot(root, &opts.paths)?;
    let mut code = runner()?;
    let mut runs = 1usize;
    if opts.once || max_runs.is_some_and(|max| runs >= max) {
        return Ok(code);
    }
    loop {
        std::thread::sleep(opts.interval);
        let current = snapshot(root, &opts.paths)?;
        if changed_paths(&baseline, &current).is_empty() {
            continue;
        }
        // Debounce: edytor zapisujący kilka plików naraz albo
        // generator w trakcie pracy — czekamy na ciszę.
        let mut settled = current;
        loop {
            std::thread::sleep(opts.interval);
            let next = snapshot(root, &opts.paths)?;
            if changed_paths(&settled, &next).is_empty() {
                break;
            }
            settled = next;
        }
        let changed = changed_paths(&baseline, &settled);
        baseline = settled;
        if changed.is_empty() {
            // Zmiana cofnęła się w trakcie debounce (zapis+undo).
            continue;
        }
        eprintln!(
            "[cola watch] {} file(s) changed, re-running: {}",
            changed.len(),
            opts.command
        );
        code = match runner() {
            Ok(code) => code,
            Err(error) => {
                eprintln!("[cola watch] command failed to start: {error}");
                1
            }
        };
        runs += 1;
        if max_runs.is_some_and(|max| runs >= max) {
            return Ok(code);
        }
        // Komenda mogła zmienić pliki źródłowe (codegen): nowy
        // baseline po uruchomieniu, inaczej watch zapętliłby się
        // na własnych zmianach. target/ i tak jest ignorowany.
        baseline = snapshot(root, &opts.paths)?;
    }
}

pub const WATCH_HELP_PL: &str = "\
cola watch — obserwuje pliki projektu i ponawia komendę po zmianie

UŻYCIE:
  cola watch [--once] [--interval CZAS] [--command KOMENDA]
             [--path ŚCIEŻKA]... [-- ARGUMENTY_KOMENDY...]
  cola watch build         skrót dla --command build

OPCJE:
  --command, -x KOMENDA    komenda cola: check (domyślnie), build,
                           test, run, clean; komenda ze spacjami
                           idzie przez shell (sh -c), np.
                           --command \"cola build && ./run.sh\"
  --once                   uruchom komendę raz i wyjdź z jej kodem
                           (bez obserwowania; do CI/smoke testu)
  --interval CZAS          polling: 500ms (domyślnie), 2s, 1.5s, 1
                           (sekundy); zakres 10ms..3600s
  --path ŚCIEŻKA           obserwuj tylko tę ścieżkę (można kilka);
                           domyślnie cały katalog projektu
  -- ARGUMENTY             argumenty dopisywane do komendy cola

Katalogi target, .git, .hg, .svn, node_modules, __pycache__ i .cola
są ignorowane, więc własny build nie zapętla watcha. Zmiany są
debounce'owane: zapis kilku plików naraz = jedno uruchomienie.
Błąd komendy nie kończy watcha; Ctrl-C kończy.";

pub const WATCH_HELP_EN: &str = "\
cola watch — watch project files and re-run a command on change

USAGE:
  cola watch [--once] [--interval TIME] [--command COMMAND]
             [--path PATH]... [-- COMMAND_ARGS...]
  cola watch build         shortcut for --command build

OPTIONS:
  --command, -x COMMAND    cola command: check (default), build,
                           test, run, clean; a command containing
                           spaces runs through the shell (sh -c),
                           e.g. --command \"cola build && ./run.sh\"
  --once                   run the command once and exit with its
                           code (no watching; for CI/smoke tests)
  --interval TIME          polling: 500ms (default), 2s, 1.5s, 1
                           (seconds); range 10ms..3600s
  --path PATH              watch only this path (repeatable);
                           default is the whole project directory
  -- ARGS                  arguments appended to the cola command

Directories target, .git, .hg, .svn, node_modules, __pycache__ and
.cola are ignored, so the build itself does not retrigger the watch.
Changes are debounced: saving several files at once is one run.
A failing command does not stop the watch; Ctrl-C does.";

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_defaults_and_options() {
        let opts = parse_watch_args(&[]).unwrap();
        assert_eq!(opts.command, "check");
        assert_eq!(opts.interval, Duration::from_millis(500));
        assert!(!opts.once);

        let opts = parse_watch_args(&args(&[
            "--once",
            "--interval=2s",
            "--command",
            "build",
            "--path",
            "src",
            "--path=Cola.rdza",
            "--",
            "--release",
            "-C",
            "x",
        ]))
        .unwrap();
        assert!(opts.once);
        assert_eq!(opts.interval, Duration::from_secs(2));
        assert_eq!(opts.command, "build");
        assert_eq!(
            opts.paths,
            vec![PathBuf::from("src"), PathBuf::from("Cola.rdza")]
        );
        assert_eq!(opts.extra_args, args(&["--release", "-C", "x"]));

        let opts = parse_watch_args(&args(&["test", "--interval", "250ms"])).unwrap();
        assert_eq!(opts.command, "test");
        assert_eq!(opts.interval, Duration::from_millis(250));
    }

    #[test]
    fn parse_rejects_bad_options() {
        assert!(parse_watch_args(&args(&["--bogus"])).is_err());
        assert!(parse_watch_args(&args(&["--interval"])).is_err());
        assert!(parse_watch_args(&args(&["--interval", "0"])).is_err());
        assert!(parse_watch_args(&args(&["--interval", "-5s"])).is_err());
        assert!(parse_watch_args(&args(&["--interval", "banana"])).is_err());
        assert!(parse_watch_args(&args(&["--interval", "99999s"])).is_err());
        assert!(parse_watch_args(&args(&["--command", "build", "--command", "test"])).is_err());
        assert!(parse_watch_args(&args(&["--command="])).is_err());
        assert!(parse_watch_args(&args(&["--path"])).is_err());
    }

    #[test]
    fn snapshot_detects_edit_add_delete_and_ignores_target() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(root.join("target/debug/app"), "binary").unwrap();

        let before = snapshot(root, &[]).unwrap();
        assert!(before.contains_key(&root.join("src/main.rs")));
        assert!(!before.contains_key(&root.join("target/debug/app")));

        // Edycja tej samej długości (hash treści, nie tylko mtime).
        fs::write(root.join("src/main.rs"), "fn main() { }\n").unwrap();
        let after_edit = snapshot(root, &[]).unwrap();
        assert_eq!(
            changed_paths(&before, &after_edit),
            vec![root.join("src/main.rs")]
        );

        fs::write(root.join("src/lib.rs"), "// lib\n").unwrap();
        fs::remove_file(root.join("src/main.rs")).unwrap();
        let after_add_delete = snapshot(root, &[]).unwrap();
        let changed = changed_paths(&after_edit, &after_add_delete);
        assert!(changed.contains(&root.join("src/lib.rs")));
        assert!(changed.contains(&root.join("src/main.rs")));

        // Zmiana tylko w target/ nie jest zmianą projektu.
        fs::write(root.join("target/debug/app"), "binary v2 longer").unwrap();
        let after_target = snapshot(root, &[]).unwrap();
        assert!(changed_paths(&after_add_delete, &after_target).is_empty());
    }

    #[test]
    fn snapshot_missing_path_is_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(snapshot(dir.path(), &[PathBuf::from("nope")]).is_err());
    }

    #[test]
    fn run_watch_once_runs_exactly_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a").unwrap();
        let opts = WatchOptions {
            once: true,
            interval: Duration::from_millis(10),
            ..WatchOptions::default()
        };
        let mut runs = 0;
        let code = run_watch(dir.path(), &opts, None, &mut || {
            runs += 1;
            Ok(7)
        })
        .unwrap();
        assert_eq!(code, 7);
        assert_eq!(runs, 1);
    }

    #[test]
    fn run_watch_reruns_on_change_and_survives_failure() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "a").unwrap();
        let opts = WatchOptions {
            interval: Duration::from_millis(10),
            ..WatchOptions::default()
        };
        let writer = file.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            fs::write(&writer, "changed content").unwrap();
        });
        let mut runs = 0;
        let code = run_watch(dir.path(), &opts, Some(2), &mut || {
            runs += 1;
            // Pierwsze uruchomienie pada: watch ma działać dalej.
            Ok(if runs == 1 { 1 } else { 0 })
        })
        .unwrap();
        handle.join().unwrap();
        assert_eq!(runs, 2);
        assert_eq!(code, 0);
    }
}
