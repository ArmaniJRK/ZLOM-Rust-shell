//! Narzędzia ZLOM: Doctor, Watch, Session, Sysmon.
//! Builtiny `doctor|watch|session|sysmon` i tryby CLI
//! `zlom doctor|watch|session|sysmon`. Rust std + własne FFI
//! inotify (Linux); bez inotify Watch spada na polling.

use crate::shell::Shell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub fn json_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn home_of(shell: Option<&Shell>) -> String {
    shell
        .and_then(|s| s.get_var("HOME").map(|v| v.to_string()))
        .or_else(|| std::env::var("HOME").ok())
        .unwrap_or_else(|| ".".into())
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn find_tool(shell: Option<&Shell>, name: &str) -> Option<PathBuf> {
    if let Some(shell) = shell {
        if let Some(p) = crate::builtins::find_in_path(shell, name) {
            return Some(p);
        }
    } else if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(':').filter(|d| d.starts_with('/')) {
            let candidate = Path::new(dir).join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    // Bundlowane programy z repo: szukamy w górę od exe i cwd.
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    let rels = [
        format!("Programs/rdza/target/release/{name}"),
        format!("Programs/swapsrv/target/release/{name}"),
        format!("Programs/zlom/target/release/{name}"),
        format!("Translations/target/release/{name}"),
        format!("rdza/target/release/{name}"),
        format!("swapsrv/target/release/{name}"),
        format!("../rdza/target/release/{name}"),
        format!("../swapsrv/target/release/{name}"),
        format!("../../Translations/target/release/{name}"),
    ];
    for root in roots {
        let mut dir = root.as_path();
        for _ in 0..6 {
            for rel in &rels {
                let candidate = dir.join(rel);
                if is_executable(&candidate) {
                    return Some(candidate);
                }
            }
            match dir.parent() {
                Some(parent) => dir = parent,
                None => break,
            }
        }
    }
    None
}

fn tool_version(path: &Path) -> Option<String> {
    let output = std::process::Command::new(path)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next().unwrap_or("").trim().to_string();
    if line.is_empty() {
        None
    } else {
        Some(line)
    }
}

#[cfg(unix)]
fn mode_of(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}
#[cfg(not(unix))]
fn mode_of(_path: &Path) -> Option<u32> {
    None
}

fn disk_free_kb(path: &Path) -> Option<(u64, u64)> {
    // df -kP <path>: Filesystem 1024-blocks Used Available Capacity Mounted
    let output = std::process::Command::new("df")
        .args(["-kP"])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().nth(1)?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    let total: u64 = fields.get(1)?.parse().ok()?;
    let avail: u64 = fields.get(3)?.parse().ok()?;
    Some((avail, total))
}

// ---------------------------------------------------------------- Doctor

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Warn => "WARN",
            Status::Fail => "FAIL",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
    pub fix: String,
}

fn check(name: &str, status: Status, detail: String, fix: &str) -> Check {
    Check {
        name: name.to_string(),
        status,
        detail,
        fix: fix.to_string(),
    }
}

pub fn doctor_checks(shell: Option<&Shell>, fix: bool) -> Vec<Check> {
    let home = home_of(shell);
    let home_path = PathBuf::from(&home);
    let mut checks = Vec::new();

    // Platforma
    match crate::platform::Platform::detect() {
        Some(p) => checks.push(check(
            "platforma",
            Status::Ok,
            format!("{p} ({})", p.rust_triple()),
            "",
        )),
        None => checks.push(check(
            "platforma",
            Status::Warn,
            format!(
                "niezadeklarowana ({}-{})",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            "obsługiwane: android-arm/arm64, termux, linux-x86_64/amd64, linux-i386",
        )),
    }

    // Programy środowiska RDZA
    for (name, required) in [
        ("zlom", true),
        ("rdza", true),
        ("cola", false),
        ("swapsrv", false),
        ("translate", false),
    ] {
        if name == "zlom" {
            checks.push(check(
                "program zlom",
                Status::Ok,
                format!("zlom {}", env!("CARGO_PKG_VERSION")),
                "",
            ));
            continue;
        }
        match find_tool(shell, name) {
            Some(path) => {
                let version = tool_version(&path).unwrap_or_else(|| "wersja nieznana".into());
                checks.push(check(
                    &format!("program {name}"),
                    Status::Ok,
                    format!("{} ({version})", path.display()),
                    "",
                ));
            }
            None => checks.push(check(
                &format!("program {name}"),
                if required { Status::Fail } else { Status::Warn },
                "nie znaleziono w PATH ani w Programs/".into(),
                "zbuduj program (cargo build --release) i dodaj katalog do PATH",
            )),
        }
    }

    // Konfiguracje
    for (label, rel, fix_hint) in [
        ("config zlom", ".zlom/config.rdza", "config init"),
        (
            "config rdza",
            ".rdza/config.rdza",
            "rdza init / utwórz ~/.rdza/config.rdza",
        ),
        (
            "config swapsrv",
            ".swapsrv/config.rdza",
            "utwórz ~/.swapsrv/config.rdza",
        ),
        ("zlomrc", ".zlomrc", "opcjonalny plik startowy, chmod 600"),
    ] {
        let path = home_path.join(rel);
        if path.is_file() {
            let mode = mode_of(&path).unwrap_or(0);
            if mode & 0o022 != 0 {
                if fix {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                    }
                    checks.push(check(
                        label,
                        Status::Ok,
                        format!("{} (chmod 600 naprawione)", path.display()),
                        "",
                    ));
                } else {
                    checks.push(check(
                        label,
                        Status::Warn,
                        format!(
                            "{} zapisywalny dla grupy/innych ({mode:03o})",
                            path.display()
                        ),
                        "chmod 600 na pliku configu",
                    ));
                }
            } else {
                checks.push(check(label, Status::Ok, path.display().to_string(), ""));
            }
        } else {
            checks.push(check(
                label,
                Status::Warn,
                format!("brak {}", path.display()),
                fix_hint,
            ));
        }
    }

    // Katalogi robocze
    for rel in [
        ".zlom",
        ".zlom/plugins",
        ".zlom/mux",
        ".zlom/sessions",
        ".rdza",
    ] {
        let path = home_path.join(rel);
        if path.is_dir() {
            checks.push(check(
                &format!("katalog {rel}"),
                Status::Ok,
                path.display().to_string(),
                "",
            ));
        } else if fix {
            let created = std::fs::create_dir_all(&path).is_ok();
            #[cfg(unix)]
            if created {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
            }
            checks.push(check(
                &format!("katalog {rel}"),
                if created { Status::Ok } else { Status::Fail },
                if created {
                    format!("utworzony {}", path.display())
                } else {
                    format!("nie można utworzyć {}", path.display())
                },
                "mkdir -p i chmod 700",
            ));
        } else {
            checks.push(check(
                &format!("katalog {rel}"),
                Status::Warn,
                format!("brak {}", path.display()),
                "doctor --fix utworzy katalogi",
            ));
        }
    }

    // PATH
    let path_var = shell
        .and_then(|s| s.get_var("PATH").map(|v| v.to_string()))
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    if path_var.is_empty() {
        checks.push(check(
            "PATH",
            Status::Fail,
            "pusty".into(),
            "export PATH=/usr/bin:/bin:$HOME/.local/bin",
        ));
    } else {
        let mut bad: Vec<String> = Vec::new();
        for dir in path_var.split(':') {
            if dir.is_empty() {
                bad.push("(pusty wpis = cwd)".into());
            } else if !dir.starts_with('/') {
                bad.push(format!("względny: {dir}"));
            } else if !Path::new(dir).is_dir() {
                bad.push(format!("brak katalogu: {dir}"));
            }
        }
        if bad.is_empty() {
            checks.push(check(
                "PATH",
                Status::Ok,
                format!("{} wpisów", path_var.split(':').count()),
                "",
            ));
        } else {
            checks.push(check(
                "PATH",
                Status::Warn,
                bad.join(", "),
                "usuń puste/względne wpisy PATH",
            ));
        }
    }

    // Tor
    let proxy = shell
        .and_then(|s| s.get_var("ALL_PROXY").map(|v| v.to_string()))
        .or_else(|| std::env::var("ALL_PROXY").ok());
    let tor_reachable = std::net::TcpStream::connect_timeout(
        &"127.0.0.1:9050".parse().unwrap(),
        Duration::from_millis(300),
    )
    .is_ok();
    match (proxy, tor_reachable) {
        (Some(p), true) => checks.push(check(
            "tor",
            Status::Ok,
            format!("ALL_PROXY={p}, SOCKS odpowiada"),
            "",
        )),
        (Some(p), false) => checks.push(check(
            "tor",
            Status::Fail,
            format!("ALL_PROXY={p}, ale 127.0.0.1:9050 nie odpowiada"),
            "uruchom tor (pkg install tor; tor) albo tor off",
        )),
        (None, true) => checks.push(check(
            "tor",
            Status::Ok,
            "SOCKS 127.0.0.1:9050 odpowiada, proxy nieustawione (tor on włącza)".into(),
            "",
        )),
        (None, false) => checks.push(check(
            "tor",
            Status::Warn,
            "brak SOCKS 127.0.0.1:9050".into(),
            "opcjonalnie: pkg install tor / Orbot",
        )),
    }

    // HOME uprawnienia i dysk
    if let Some(mode) = mode_of(&home_path) {
        if mode & 0o022 != 0 {
            checks.push(check(
                "HOME uprawnienia",
                Status::Warn,
                format!("{home} zapisywalny dla grupy/innych ({mode:03o})"),
                "chmod 700 $HOME",
            ));
        } else {
            checks.push(check(
                "HOME uprawnienia",
                Status::Ok,
                format!("{home} ({mode:03o})"),
                "",
            ));
        }
    }
    match disk_free_kb(&home_path) {
        Some((avail, total)) if total > 0 => {
            let used_pct = 100.0 * (1.0 - avail as f64 / total as f64);
            let status = if used_pct > 95.0 {
                Status::Fail
            } else if used_pct > 85.0 {
                Status::Warn
            } else {
                Status::Ok
            };
            checks.push(check(
                "dysk",
                status,
                format!(
                    "wolne {:.1} GiB z {:.1} GiB ({used_pct:.0}% zajęte)",
                    avail as f64 / 1048576.0,
                    total as f64 / 1048576.0
                ),
                "zwolnij miejsce (rdza cache-clean, cargo clean)",
            ));
        }
        _ => checks.push(check(
            "dysk",
            Status::Warn,
            "nie udało się odczytać df".into(),
            "sprawdź df -h",
        )),
    }

    checks
}

pub fn cmd_doctor(
    shell: Option<&Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut json = false;
    let mut fix = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--fix" => fix = true,
            "--help" | "-h" => {
                let _ = writeln!(out, "doctor [--json] [--fix] — diagnostyka środowiska RDZA: programy, configi, platforma, tor, PATH, uprawnienia, dysk");
                return 0;
            }
            other => {
                let _ = writeln!(err, "zlom: doctor: nieznana opcja {other}");
                return 2;
            }
        }
    }
    let checks = doctor_checks(shell, fix);
    let fails = checks.iter().filter(|c| c.status == Status::Fail).count();
    let warns = checks.iter().filter(|c| c.status == Status::Warn).count();
    if json {
        let items: Vec<String> = checks
            .iter()
            .map(|c| {
                format!(
                    "{{\"name\":\"{}\",\"status\":\"{}\",\"detail\":\"{}\",\"fix\":\"{}\"}}",
                    json_escape(&c.name),
                    c.status.label().to_lowercase(),
                    json_escape(&c.detail),
                    json_escape(&c.fix)
                )
            })
            .collect();
        let _ = writeln!(
            out,
            "{{\"checks\":[{}],\"fail\":{fails},\"warn\":{warns}}}",
            items.join(",")
        );
    } else {
        let _ = writeln!(out, "ZLOM Doctor — środowisko RDZA");
        for c in &checks {
            let _ = writeln!(out, "[{}] {}: {}", c.status.label(), c.name, c.detail);
            if c.status != Status::Ok && !c.fix.is_empty() {
                let _ = writeln!(out, "       naprawa: {}", c.fix);
            }
        }
        let _ = writeln!(
            out,
            "podsumowanie: {} FAIL, {} WARN, {} OK",
            fails,
            warns,
            checks.len() - fails - warns
        );
    }
    if fails > 0 {
        1
    } else {
        0
    }
}

// ----------------------------------------------------------------- Watch

#[derive(Clone, PartialEq, Debug)]
pub struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn snapshot(paths: &[PathBuf], recursive: bool) -> BTreeMap<PathBuf, FileStamp> {
    let mut map = BTreeMap::new();
    let mut stack: Vec<PathBuf> = paths.to_vec();
    let mut visited = 0usize;
    while let Some(path) = stack.pop() {
        visited += 1;
        if visited > 20000 {
            break;
        }
        match std::fs::symlink_metadata(&path) {
            Ok(meta) => {
                map.insert(
                    path.clone(),
                    FileStamp {
                        len: meta.len(),
                        modified: meta.modified().ok(),
                    },
                );
                if recursive && meta.is_dir() {
                    if let Ok(entries) = std::fs::read_dir(&path) {
                        for entry in entries.filter_map(|e| e.ok()) {
                            stack.push(entry.path());
                        }
                    }
                }
            }
            Err(_) => {
                map.insert(
                    path.clone(),
                    FileStamp {
                        len: 0,
                        modified: None,
                    },
                );
            }
        }
    }
    map
}

pub fn diff_snapshots(
    old: &BTreeMap<PathBuf, FileStamp>,
    new: &BTreeMap<PathBuf, FileStamp>,
) -> Vec<PathBuf> {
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

#[cfg(target_os = "linux")]
mod inotify {
    use std::ffi::CString;
    use std::os::unix::io::RawFd;
    use std::path::Path;

    extern "C" {
        fn inotify_init1(flags: i32) -> RawFd;
        fn inotify_add_watch(fd: RawFd, path: *const u8, mask: u32) -> i32;
        #[allow(improper_ctypes)]
        #[link_name = "read"]
        fn read_ffi(fd: RawFd, buf: *mut std::ffi::c_void, count: usize) -> isize;
        fn close(fd: RawFd) -> i32;
        #[link_name = "poll"]
        fn poll_ffi(fds: *mut std::ffi::c_void, nfds: u64, timeout: i32) -> i32;
    }
    #[repr(C)]
    struct PollFd {
        fd: RawFd,
        events: i16,
        revents: i16,
    }
    const IN_NONBLOCK: i32 = 0o4000;
    const IN_CLOEXEC: i32 = 0o2000000;
    const IN_MODIFY: u32 = 0x0000_0002;
    const IN_ATTRIB: u32 = 0x0000_0004;
    const IN_MOVED_FROM: u32 = 0x0000_0040;
    const IN_MOVED_TO: u32 = 0x0000_0080;
    const IN_CREATE: u32 = 0x0000_0100;
    const IN_DELETE: u32 = 0x0000_0200;
    const IN_DELETE_SELF: u32 = 0x0000_0400;
    const IN_MOVE_SELF: u32 = 0x0000_0800;

    pub struct Inotify {
        fd: RawFd,
    }
    impl Inotify {
        pub fn new(paths: &[std::path::PathBuf]) -> Option<Inotify> {
            let fd = unsafe { inotify_init1(IN_NONBLOCK | IN_CLOEXEC) };
            if fd < 0 {
                return None;
            }
            let mask = IN_MODIFY
                | IN_ATTRIB
                | IN_MOVED_FROM
                | IN_MOVED_TO
                | IN_CREATE
                | IN_DELETE
                | IN_DELETE_SELF
                | IN_MOVE_SELF;
            let mut added = 0;
            for path in paths {
                if add(fd, path, mask) {
                    added += 1;
                }
                // Dla pliku obserwuj też katalog nadrzędny (create/delete).
                if path.is_file() {
                    if let Some(parent) = path.parent() {
                        if add(fd, parent, mask) {
                            added += 1;
                        }
                    }
                }
            }
            if added == 0 {
                unsafe { close(fd) };
                return None;
            }
            Some(Inotify { fd })
        }
        /// Czeka do timeout_ms; true gdy przyszło zdarzenie.
        pub fn wait_event(&self, timeout_ms: i32) -> bool {
            let mut pfd = PollFd {
                fd: self.fd,
                events: 1, // POLLIN
                revents: 0,
            };
            let ready = unsafe {
                poll_ffi(
                    &mut pfd as *mut PollFd as *mut std::ffi::c_void,
                    1,
                    timeout_ms,
                )
            };
            if ready > 0 && pfd.revents & 1 != 0 {
                let mut buf = [0u8; 8192];
                let _ = unsafe {
                    read_ffi(
                        self.fd,
                        buf.as_mut_ptr() as *mut std::ffi::c_void,
                        buf.len(),
                    )
                };
                true
            } else {
                false
            }
        }
    }
    fn add(fd: RawFd, path: &Path, mask: u32) -> bool {
        let Ok(cpath) = CString::new(path.as_os_str().as_encoded_bytes()) else {
            return false;
        };
        unsafe { inotify_add_watch(fd, cpath.as_ptr() as *const u8, mask) >= 0 }
    }
    impl Drop for Inotify {
        fn drop(&mut self) {
            unsafe { close(self.fd) };
        }
    }
}

pub struct WatchOptions {
    pub paths: Vec<PathBuf>,
    pub command: Option<String>,
    pub interval_ms: u64,
    pub debounce_ms: u64,
    pub recursive: bool,
    pub max_events: Option<usize>,
    pub timeout_secs: Option<u64>,
    pub polling: bool,
}

pub fn run_watch(opts: &WatchOptions, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if opts.paths.is_empty() {
        let _ = writeln!(err, "zlom: watch: podaj ścieżkę");
        return 2;
    }
    #[cfg(target_os = "linux")]
    let ino = if opts.polling {
        None
    } else {
        inotify::Inotify::new(&opts.paths)
    };
    #[cfg(not(target_os = "linux"))]
    let ino: Option<()> = None;
    let backend = if ino.is_some() { "inotify" } else { "polling" };
    let _ = writeln!(
        out,
        "watch ({backend}): {}",
        opts.paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = out.flush();
    let mut current = snapshot(&opts.paths, opts.recursive);
    let start = Instant::now();
    let mut events = 0usize;
    loop {
        if let Some(timeout) = opts.timeout_secs {
            if start.elapsed() >= Duration::from_secs(timeout) {
                return 0;
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(ino) = &ino {
            ino.wait_event(opts.interval_ms as i32);
        } else {
            std::thread::sleep(Duration::from_millis(opts.interval_ms));
        }
        #[cfg(not(target_os = "linux"))]
        std::thread::sleep(Duration::from_millis(opts.interval_ms));
        let next = snapshot(&opts.paths, opts.recursive);
        let changed = diff_snapshots(&current, &next);
        if changed.is_empty() {
            current = next;
            continue;
        }
        // Debounce: czekaj aż zmiany ucichną.
        if opts.debounce_ms > 0 {
            std::thread::sleep(Duration::from_millis(opts.debounce_ms));
        }
        let settled = snapshot(&opts.paths, opts.recursive);
        let changed = diff_snapshots(&current, &settled);
        current = settled;
        if changed.is_empty() {
            continue;
        }
        events += 1;
        for path in &changed {
            let _ = writeln!(out, "zmiana: {}", path.display());
        }
        let _ = out.flush();
        if let Some(command) = &opts.command {
            let status = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(command)
                .env(
                    "ZLOM_WATCH_PATH",
                    changed
                        .first()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                )
                .env(
                    "ZLOM_WATCH_PATHS",
                    changed
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(":"),
                )
                .status();
            match status {
                Ok(s) => {
                    let _ = writeln!(out, "watch: komenda status {}", s.code().unwrap_or(-1));
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: watch: komenda: {e}");
                }
            }
            let _ = out.flush();
        }
        if let Some(max) = opts.max_events {
            if events >= max {
                return 0;
            }
        }
    }
}

pub fn cmd_watch(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut opts = WatchOptions {
        paths: Vec::new(),
        command: None,
        interval_ms: 500,
        debounce_ms: 200,
        recursive: false,
        max_events: None,
        timeout_secs: None,
        polling: false,
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let take = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        match arg.as_str() {
            "--help" | "-h" => {
                let _ = writeln!(out, "watch <ścieżka...> [--exec KOMENDA] [--interval MS] [--debounce MS] [-r] [--polling] [--max-events N] [--timeout S]\n  monitoruje pliki (inotify, fallback polling), po zmianie uruchamia komendę ($ZLOM_WATCH_PATH)");
                return 0;
            }
            "--exec" | "-e" => opts.command = take(&mut i),
            "--interval" => {
                opts.interval_ms = take(&mut i).and_then(|v| v.parse().ok()).unwrap_or(500)
            }
            "--debounce" => {
                opts.debounce_ms = take(&mut i).and_then(|v| v.parse().ok()).unwrap_or(200)
            }
            "-r" | "--recursive" => opts.recursive = true,
            "--polling" => opts.polling = true,
            "--max-events" => opts.max_events = take(&mut i).and_then(|v| v.parse().ok()),
            "--timeout" => opts.timeout_secs = take(&mut i).and_then(|v| v.parse().ok()),
            "--" => {
                let rest: Vec<String> = args[i + 1..].to_vec();
                if !rest.is_empty() {
                    opts.command = Some(rest.join(" "));
                }
                break;
            }
            other if other.starts_with('-') => {
                let _ = writeln!(err, "zlom: watch: nieznana opcja {other}");
                return 2;
            }
            path => opts.paths.push(PathBuf::from(path)),
        }
        i += 1;
    }
    run_watch(&opts, out, err)
}

// --------------------------------------------------------------- Session

pub fn session_dir(shell: Option<&Shell>) -> PathBuf {
    if let Ok(dir) = std::env::var("ZLOM_SESSION_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(home_of(shell)).join(".zlom").join("sessions")
}

#[derive(Default, Debug, PartialEq)]
pub struct SavedSession {
    pub name: String,
    pub cwd: String,
    pub vars: BTreeMap<String, String>,
    pub aliases: BTreeMap<String, String>,
    pub history: Vec<String>,
}

fn sensitive_key(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "TOKEN",
        "PASSWORD",
        "SECRET",
        "KEY",
        "PASSWD",
        "CREDENTIAL",
        "PROXY",
        "AUTH",
    ]
    .iter()
    .any(|needle| upper.contains(needle))
        || upper.starts_with("JARVIS_")
        || upper.starts_with("HATCH_")
}

/// Wartość z danymi logowania w URL (scheme://user:haslo@host)
/// nigdy nie trafia do zapisanej sesji.
fn sensitive_value(value: &str) -> bool {
    if let Some(rest) = value.split("://").nth(1) {
        let authority = rest.split('/').next().unwrap_or("");
        if authority.contains('@') && authority.contains(':') {
            return true;
        }
    }
    false
}

pub fn serialize_session(session: &SavedSession) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "session {{\n  name = \"{}\"\n  cwd = \"{}\"\n}}\n",
        json_escape(&session.name),
        json_escape(&session.cwd)
    ));
    out.push_str("env {\n");
    for (k, v) in &session.vars {
        out.push_str(&format!("  {} = \"{}\"\n", k, json_escape(v)));
    }
    out.push_str("}\naliases {\n");
    for (k, v) in &session.aliases {
        out.push_str(&format!("  {} = \"{}\"\n", k, json_escape(v)));
    }
    out.push_str("}\nhistory {\n");
    for entry in &session.history {
        out.push_str(&format!("  entry = \"{}\"\n", json_escape(entry)));
    }
    out.push_str("}\n");
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn parse_session(text: &str) -> SavedSession {
    let mut session = SavedSession::default();
    let mut block = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_suffix('{') {
            block = name.trim().to_string();
            continue;
        }
        if line == "}" {
            block.clear();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim().to_string();
            let raw = value.trim();
            let raw = raw
                .strip_prefix('"')
                .and_then(|r| r.strip_suffix('"'))
                .unwrap_or(raw);
            let value = unescape(raw);
            match block.as_str() {
                "session" if key == "name" => session.name = value,
                "session" if key == "cwd" => session.cwd = value,
                "env" => {
                    session.vars.insert(key, value);
                }
                "aliases" => {
                    session.aliases.insert(key, value);
                }
                "history" => session.history.push(value),
                _ => {}
            }
        }
    }
    session
}

pub fn cmd_session(
    shell: Option<&mut Shell>,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let dir = session_dir(shell.as_deref());
    let sub = args.first().map(|s| s.as_str()).unwrap_or("list");
    match sub {
        "--help" | "-h" | "help" => {
            let _ = writeln!(out, "session list|save <nazwa> [--mux]|restore <nazwa>|show <nazwa>|delete <nazwa>|mux <nazwa>|publish <nazwa> [wersja]|fetch <nazwa> [wersja]\n  zapisane sesje: cwd/env/aliasy/historia w ~/.zlom/sessions/<nazwa>.rdza; mux = sesja multipleksera; publish/fetch = artefakt rdza-package w SWAPSRV");
            0
        }
        "list" => {
            let mut names = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let file = entry.file_name().to_string_lossy().to_string();
                    if let Some(name) = file.strip_suffix(".rdza") {
                        names.push(name.to_string());
                    }
                }
            }
            names.sort();
            for name in &names {
                let _ = writeln!(out, "sesja {name}");
            }
            for name in crate::mux::list_sessions() {
                let _ = writeln!(out, "mux {name} (aktywna)");
            }
            if names.is_empty() {
                let _ = writeln!(out, "brak zapisanych sesji (session save <nazwa>)");
            }
            0
        }
        "save" => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: session save: podaj nazwę");
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                let _ = writeln!(err, "zlom: session: nieprawidłowa nazwa {name}");
                return 2;
            }
            let cwd = std::env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let mut session = SavedSession {
                name: name.clone(),
                cwd: cwd.clone(),
                ..Default::default()
            };
            if let Some(shell) = shell.as_deref() {
                for (k, v) in &shell.vars {
                    if shell.exported.contains(k) && !sensitive_key(k) && !sensitive_value(v) {
                        session.vars.insert(k.clone(), v.clone());
                    }
                }
                session.aliases = shell.aliases.clone();
                let start = shell.history.len().saturating_sub(200);
                session.history = shell.history[start..].to_vec();
            } else {
                for (k, v) in std::env::vars() {
                    if !sensitive_key(&k) && !sensitive_value(&v) {
                        session.vars.insert(k, v);
                    }
                }
            }
            if let Err(e) = std::fs::create_dir_all(&dir) {
                let _ = writeln!(err, "zlom: session: {e}");
                return 1;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            let path = dir.join(format!("{name}.rdza"));
            // Bez podążania za symlinkiem: usuń istniejący symlink.
            if std::fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                let _ = std::fs::remove_file(&path);
            }
            match std::fs::write(&path, serialize_session(&session)) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                    }
                    let _ = writeln!(out, "sesja {name} zapisana: {}", path.display());
                    if args.iter().any(|a| a == "--mux") {
                        return crate::mux::run_cli(&[
                            "new".into(),
                            name.clone(),
                            cwd,
                            "-d".into(),
                        ]);
                    }
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: session: {e}");
                    1
                }
            }
        }
        "publish" | "fetch" => {
            // Artefakt sesji/narzędzia w SWAPSRV jako rdza-package.
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: session {sub}: podaj nazwę");
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                let _ = writeln!(err, "zlom: session: nieprawidłowa nazwa {name}");
                return 2;
            }
            let version = args.get(2).cloned().unwrap_or_else(|| "0.1.0".into());
            let path = dir.join(format!("{name}.rdza"));
            let a: Vec<String> = if sub == "publish" {
                vec![
                    "put".into(),
                    path.to_string_lossy().into_owned(),
                    "--name".into(),
                    format!("session-{name}"),
                    "--version".into(),
                    version,
                    "--kind".into(),
                    "rdza-package".into(),
                ]
            } else {
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    let _ = writeln!(err, "zlom: session: {e}");
                    return 1;
                }
                vec![
                    "get".into(),
                    format!("session-{name}"),
                    version,
                    "--kind".into(),
                    "rdza-package".into(),
                    "-o".into(),
                    path.to_string_lossy().into_owned(),
                ]
            };
            match std::process::Command::new("swapsrv").args(&a).status() {
                Ok(st) => st.code().unwrap_or(1),
                Err(e) => {
                    let _ = writeln!(err, "zlom: session: swapsrv: {e}");
                    1
                }
            }
        }
        "show" | "restore" => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(err, "zlom: session {sub}: podaj nazwę");
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                let _ = writeln!(err, "zlom: session: nieprawidłowa nazwa {name}");
                return 2;
            }
            let path = dir.join(format!("{name}.rdza"));
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) => {
                    let _ = writeln!(err, "zlom: session {name}: {e}");
                    return 1;
                }
            };
            let session = parse_session(&text);
            if sub == "show" {
                let _ = write!(out, "{text}");
                return 0;
            }
            // restore
            if !session.cwd.is_empty() {
                if let Err(e) = std::env::set_current_dir(&session.cwd) {
                    let _ = writeln!(err, "zlom: session: cd {}: {e}", session.cwd);
                    return 1;
                }
            }
            if let Some(shell) = shell {
                for (k, v) in &session.vars {
                    shell.set_var(k, v, true);
                }
                for (k, v) in &session.aliases {
                    shell.aliases.insert(k.clone(), v.clone());
                }
                for entry in &session.history {
                    if !shell.history.contains(entry) {
                        shell.history.push(entry.clone());
                    }
                }
                shell.set_var("PWD", &session.cwd, true);
                shell.set_var("ZLOM_SESSION", name, true);
            } else {
                for (k, v) in &session.vars {
                    std::env::set_var(k, v);
                }
                let _ = writeln!(out, "cd {}", session.cwd);
            }
            let _ = writeln!(out, "sesja {name} przywrócona: {}", session.cwd);
            0
        }
        "delete" | "rm" => {
            let Some(name) = args.get(1) else {
                return 2;
            };
            if !crate::mux::valid_session_name(name) {
                return 2;
            }
            match std::fs::remove_file(dir.join(format!("{name}.rdza"))) {
                Ok(()) => {
                    let _ = writeln!(out, "sesja {name} usunięta");
                    0
                }
                Err(e) => {
                    let _ = writeln!(err, "zlom: session: {e}");
                    1
                }
            }
        }
        "mux" => {
            let Some(name) = args.get(1) else {
                return crate::mux::run_cli(&["list".into()]);
            };
            if crate::mux::list_sessions().contains(name) {
                crate::mux::run_cli(&["attach".into(), name.clone()])
            } else {
                // Przywróć cwd z zapisanej sesji, jeśli istnieje.
                let path = dir.join(format!("{name}.rdza"));
                let cwd = std::fs::read_to_string(&path)
                    .map(|t| parse_session(&t).cwd)
                    .ok()
                    .filter(|c| !c.is_empty())
                    .unwrap_or_else(|| {
                        std::env::current_dir()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| ".".into())
                    });
                crate::mux::run_cli(&["new".into(), name.clone(), cwd])
            }
        }
        other => {
            let _ = writeln!(
                err,
                "zlom: session: nieznana akcja {other} (list|save|restore|show|delete|mux)"
            );
            2
        }
    }
}

// ---------------------------------------------------------------- Sysmon

#[derive(Default, Clone, Debug)]
pub struct SysSnapshot {
    pub cpu_pct: f64,
    pub cpu_cores: usize,
    pub mem_total_kb: u64,
    pub mem_avail_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub load: [f64; 3],
    pub uptime_secs: u64,
    pub disk_used_pct: f64,
    pub disk_avail_kb: u64,
    pub net_rx_bytes: u64,
    pub net_tx_bytes: u64,
    pub processes: Vec<ProcInfo>,
}

#[derive(Clone, Debug)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub cpu_ticks: u64,
    pub rss_kb: u64,
}

impl SysSnapshot {
    pub fn mem_used_pct(&self) -> f64 {
        if self.mem_total_kb == 0 {
            0.0
        } else {
            100.0 * (1.0 - self.mem_avail_kb as f64 / self.mem_total_kb as f64)
        }
    }
}

pub fn parse_cpu_times(stat: &str) -> Option<(u64, u64, usize)> {
    let mut total = None;
    let mut cores = 0usize;
    for line in stat.lines() {
        if line.starts_with("cpu ") {
            let fields: Vec<u64> = line
                .strip_prefix("cpu ")
                .unwrap_or("")
                .split_whitespace()
                .filter_map(|f| f.parse().ok())
                .collect();
            if fields.len() >= 5 {
                let idle = fields[3] + fields[4]; // idle + iowait
                total = Some((fields.iter().sum(), idle));
            }
        } else if line.starts_with("cpu") {
            cores += 1;
        }
    }
    total.map(|(t, idle)| (t, idle, cores))
}

pub fn cpu_percent(before: (u64, u64), after: (u64, u64)) -> f64 {
    let total_delta = after.0.saturating_sub(before.0) as f64;
    let idle_delta = after.1.saturating_sub(before.1) as f64;
    if total_delta <= 0.0 {
        0.0
    } else {
        (100.0 * (1.0 - idle_delta / total_delta)).clamp(0.0, 100.0)
    }
}

pub fn parse_meminfo(text: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        if let Some((key, rest)) = line.split_once(':') {
            if let Some(value) = rest.split_whitespace().next().and_then(|v| v.parse().ok()) {
                map.insert(key.to_string(), value);
            }
        }
    }
    map
}

pub fn parse_net_dev(text: &str) -> (u64, u64) {
    let mut rx = 0u64;
    let mut tx = 0u64;
    for line in text.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        if iface.trim() == "lo" {
            continue;
        }
        let fields: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|f| f.parse().ok())
            .collect();
        if fields.len() >= 9 {
            rx += fields[0];
            tx += fields[8];
        }
    }
    (rx, tx)
}

pub fn parse_proc_stat(text: &str) -> Option<(u32, String, u64, u64)> {
    // pid (comm) state ppid ... utime(14) stime(15) ... rss(24, strony)
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let pid: u32 = text[..open].trim().parse().ok()?;
    let name = text[open + 1..close].to_string();
    let rest: Vec<&str> = text[close + 2..].split_whitespace().collect();
    // rest[0] = pole 3 (state); utime = pole 14 -> rest[11]
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    let rss_pages: i64 = rest.get(21).and_then(|v| v.parse().ok()).unwrap_or(0);
    let rss_kb = if rss_pages > 0 {
        rss_pages as u64 * 4
    } else {
        0
    };
    Some((pid, name, utime + stime, rss_kb))
}

fn read_processes(limit: usize) -> Vec<ProcInfo> {
    let mut procs = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(entry.path().join("stat")) {
                if let Some((pid, comm, ticks, rss_kb)) = parse_proc_stat(&text) {
                    procs.push(ProcInfo {
                        pid,
                        name: comm,
                        cpu_ticks: ticks,
                        rss_kb,
                    });
                }
            }
        }
    }
    procs.sort_by(|a, b| b.cpu_ticks.cmp(&a.cpu_ticks).then(b.rss_kb.cmp(&a.rss_kb)));
    procs.truncate(limit);
    procs
}

pub fn sys_snapshot(sample_ms: u64) -> SysSnapshot {
    let mut snap = SysSnapshot::default();
    let stat1 = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let before = parse_cpu_times(&stat1);
    if sample_ms > 0 {
        std::thread::sleep(Duration::from_millis(sample_ms));
    }
    let stat2 = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    if let (Some((t1, i1, _)), Some((t2, i2, cores))) = (before, parse_cpu_times(&stat2)) {
        snap.cpu_pct = cpu_percent((t1, i1), (t2, i2));
        snap.cpu_cores = cores;
    }
    let mem = parse_meminfo(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
    snap.mem_total_kb = *mem.get("MemTotal").unwrap_or(&0);
    snap.mem_avail_kb = *mem
        .get("MemAvailable")
        .or_else(|| mem.get("MemFree"))
        .unwrap_or(&0);
    snap.swap_total_kb = *mem.get("SwapTotal").unwrap_or(&0);
    snap.swap_free_kb = *mem.get("SwapFree").unwrap_or(&0);
    if let Ok(load) = std::fs::read_to_string("/proc/loadavg") {
        let fields: Vec<f64> = load
            .split_whitespace()
            .take(3)
            .filter_map(|f| f.parse().ok())
            .collect();
        for (i, value) in fields.into_iter().enumerate() {
            snap.load[i] = value;
        }
    }
    if let Ok(uptime) = std::fs::read_to_string("/proc/uptime") {
        snap.uptime_secs = uptime
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| v as u64)
            .unwrap_or(0);
    }
    if let Some((avail, total)) = disk_free_kb(Path::new("/")) {
        snap.disk_avail_kb = avail;
        if total > 0 {
            snap.disk_used_pct = 100.0 * (1.0 - avail as f64 / total as f64);
        }
    }
    let (rx, tx) = parse_net_dev(&std::fs::read_to_string("/proc/net/dev").unwrap_or_default());
    snap.net_rx_bytes = rx;
    snap.net_tx_bytes = tx;
    snap.processes = read_processes(10);
    snap
}

fn bar(pct: f64, width: usize) -> String {
    let filled = ((pct.clamp(0.0, 100.0) / 100.0) * width as f64).round() as usize;
    format!("[{}{}]", "#".repeat(filled), "-".repeat(width - filled))
}

pub fn format_snapshot(snap: &SysSnapshot) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "CPU  {} {:5.1}%  ({} rdzeni, load {:.2} {:.2} {:.2})\n",
        bar(snap.cpu_pct, 20),
        snap.cpu_pct,
        snap.cpu_cores,
        snap.load[0],
        snap.load[1],
        snap.load[2]
    ));
    out.push_str(&format!(
        "RAM  {} {:5.1}%  (wolne {:.1} GiB z {:.1} GiB, swap wolny {:.1} GiB)\n",
        bar(snap.mem_used_pct(), 20),
        snap.mem_used_pct(),
        snap.mem_avail_kb as f64 / 1048576.0,
        snap.mem_total_kb as f64 / 1048576.0,
        snap.swap_free_kb as f64 / 1048576.0
    ));
    out.push_str(&format!(
        "DYSK {} {:5.1}%  (wolne {:.1} GiB na /)\n",
        bar(snap.disk_used_pct, 20),
        snap.disk_used_pct,
        snap.disk_avail_kb as f64 / 1048576.0
    ));
    out.push_str(&format!(
        "SIEĆ rx {:.1} MiB  tx {:.1} MiB   uptime {}d {}h {}m\n",
        snap.net_rx_bytes as f64 / 1048576.0,
        snap.net_tx_bytes as f64 / 1048576.0,
        snap.uptime_secs / 86400,
        (snap.uptime_secs % 86400) / 3600,
        (snap.uptime_secs % 3600) / 60
    ));
    out.push_str("PID    RSS MiB  CPU ticki  NAZWA\n");
    for proc in &snap.processes {
        out.push_str(&format!(
            "{:<6} {:7.1}  {:9}  {}\n",
            proc.pid,
            proc.rss_kb as f64 / 1024.0,
            proc.cpu_ticks,
            proc.name
        ));
    }
    out
}

pub fn snapshot_json(snap: &SysSnapshot) -> String {
    let procs: Vec<String> = snap
        .processes
        .iter()
        .map(|p| {
            format!(
                "{{\"pid\":{},\"name\":\"{}\",\"cpu_ticks\":{},\"rss_kb\":{}}}",
                p.pid,
                json_escape(&p.name),
                p.cpu_ticks,
                p.rss_kb
            )
        })
        .collect();
    format!(
        "{{\"cpu_pct\":{:.1},\"cpu_cores\":{},\"mem_total_kb\":{},\"mem_avail_kb\":{},\"mem_used_pct\":{:.1},\"swap_total_kb\":{},\"swap_free_kb\":{},\"load\":[{:.2},{:.2},{:.2}],\"uptime_secs\":{},\"disk_used_pct\":{:.1},\"disk_avail_kb\":{},\"net_rx_bytes\":{},\"net_tx_bytes\":{},\"processes\":[{}]}}",
        snap.cpu_pct,
        snap.cpu_cores,
        snap.mem_total_kb,
        snap.mem_avail_kb,
        snap.mem_used_pct(),
        snap.swap_total_kb,
        snap.swap_free_kb,
        snap.load[0],
        snap.load[1],
        snap.load[2],
        snap.uptime_secs,
        snap.disk_used_pct,
        snap.disk_avail_kb,
        snap.net_rx_bytes,
        snap.net_tx_bytes,
        procs.join(",")
    )
}

pub fn cmd_sysmon(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut json = false;
    let mut top = false;
    let mut count: usize = 1;
    let mut interval_ms: u64 = 1000;
    let mut cpu_max: Option<f64> = None;
    let mut mem_max: Option<f64> = None;
    let mut disk_max: Option<f64> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let take = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        match arg.as_str() {
            "--help" | "-h" => {
                let _ = writeln!(out, "sysmon [--json] [--top] [--count N] [--interval MS] [--cpu-max PCT] [--mem-max PCT] [--disk-max PCT]\n  monitoring systemu z /proc: CPU/RAM/dysk/sieć/procesy; przekroczenie progu = ALERT i status 2");
                return 0;
            }
            "--json" => json = true,
            "--top" => top = true,
            "--count" => count = take(&mut i).and_then(|v| v.parse().ok()).unwrap_or(1),
            "--interval" => interval_ms = take(&mut i).and_then(|v| v.parse().ok()).unwrap_or(1000),
            "--cpu-max" => cpu_max = take(&mut i).and_then(|v| v.parse().ok()),
            "--mem-max" => mem_max = take(&mut i).and_then(|v| v.parse().ok()),
            "--disk-max" => disk_max = take(&mut i).and_then(|v| v.parse().ok()),
            other => {
                let _ = writeln!(err, "zlom: sysmon: nieznana opcja {other}");
                return 2;
            }
        }
        i += 1;
    }
    if top && count == 1 {
        count = usize::MAX;
    }
    let mut status = 0;
    let mut done = 0usize;
    loop {
        let snap = sys_snapshot(200);
        if top && !json {
            let _ = writeln!(out, "\x1b[2J\x1b[HZLOM Sysmon (Ctrl-C kończy)");
        }
        if json {
            let _ = writeln!(out, "{}", snapshot_json(&snap));
        } else {
            let _ = write!(out, "{}", format_snapshot(&snap));
        }
        for (label, value, limit) in [
            ("cpu", snap.cpu_pct, cpu_max),
            ("mem", snap.mem_used_pct(), mem_max),
            ("disk", snap.disk_used_pct, disk_max),
        ] {
            if let Some(limit) = limit {
                if value > limit {
                    let _ = writeln!(out, "ALERT {label}: {value:.1}% > próg {limit:.1}%");
                    status = 2;
                }
            }
        }
        let _ = out.flush();
        done += 1;
        if done >= count {
            break;
        }
        std::thread::sleep(Duration::from_millis(interval_ms));
    }
    status
}

// ----------------------------------------------------------------- testy

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_parse_and_percent() {
        let stat = "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\ncpu1 50 0 50 400 0 0 0 0 0 0\n";
        let (total, idle, cores) = parse_cpu_times(stat).unwrap();
        assert_eq!((total, idle, cores), (1000, 800, 2));
        assert!((cpu_percent((1000, 800), (2000, 1300)) - 50.0).abs() < 0.01);
        assert_eq!(cpu_percent((1000, 800), (1000, 800)), 0.0);
    }

    #[test]
    fn meminfo_and_net_parse() {
        let mem = parse_meminfo("MemTotal: 1000 kB\nMemAvailable: 250 kB\n");
        assert_eq!(mem["MemTotal"], 1000);
        let net = "Inter-| Receive | Transmit\n face |bytes packets|bytes packets\n  eth0: 1000 1 0 0 0 0 0 0 2000 1 0 0 0 0 0 0\n    lo: 500 1 0 0 0 0 0 0 500 1 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(net), (1000, 2000));
    }

    #[test]
    fn proc_stat_parse() {
        let line =
            "123 (zlom (test)) S 1 123 123 0 -1 0 0 0 0 0 30 10 0 0 20 0 1 0 100 1000000 250";
        let (pid, name, ticks, rss) = parse_proc_stat(line).unwrap();
        assert_eq!(pid, 123);
        assert_eq!(name, "zlom (test)");
        assert_eq!(ticks, 40);
        assert_eq!(rss, 1000);
    }

    #[test]
    fn session_roundtrip_and_sensitive() {
        let mut session = SavedSession {
            name: "projekt".into(),
            cwd: "/tmp/x".into(),
            ..Default::default()
        };
        session.vars.insert("FOO".into(), "bar \"q\"".into());
        session.aliases.insert("ll".into(), "ls -l".into());
        session.history.push("echo cześć".into());
        let parsed = parse_session(&serialize_session(&session));
        assert_eq!(parsed, session);
        assert!(sensitive_key("SWAPSRV_TOKEN"));
        assert!(sensitive_key("MY_SECRET"));
        assert!(!sensitive_key("PATH"));
    }

    #[test]
    fn snapshot_diff_detects_change() {
        let dir = std::env::temp_dir().join(format!("zlom-watch-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("a.txt");
        std::fs::write(&file, "jeden").unwrap();
        let before = snapshot(std::slice::from_ref(&dir), true);
        std::fs::write(&file, "jeden dwa trzy").unwrap();
        let after = snapshot(std::slice::from_ref(&dir), true);
        let changed = diff_snapshots(&before, &after);
        assert!(changed.contains(&file));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn doctor_json_and_checks() {
        let checks = doctor_checks(None, false);
        assert!(checks.iter().any(|c| c.name == "platforma"));
        assert!(checks
            .iter()
            .any(|c| c.name == "program zlom" && c.status == Status::Ok));
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let _ = cmd_doctor(None, &["--json".into()], &mut out, &mut err);
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("{\"checks\":["));
    }

    #[test]
    fn sysmon_snapshot_and_json() {
        let snap = sys_snapshot(10);
        assert!(snap.mem_total_kb > 0);
        let json = snapshot_json(&snap);
        assert!(json.contains("\"cpu_pct\""));
        assert!(format_snapshot(&snap).contains("CPU"));
    }
}
