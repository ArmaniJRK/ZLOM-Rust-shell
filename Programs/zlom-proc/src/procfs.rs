//! Rdzeń Rust menedżera procesów: odczyt /proc (stat, status,
//! cmdline, meminfo, loadavg, uptime), budowa drzewa procesów,
//! snapshot w stylu top, JSON i zasady bezpieczeństwa sygnałów.
//! Parsowanie jest czystymi funkcjami na tekście, więc testy karmią
//! je fixture'ami bez dotykania prawdziwego /proc.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: i32,
    pub ppid: i32,
    /// Nazwa z comm w /proc/<pid>/stat (może być obcięta do 15 znaków).
    pub name: String,
    /// Pełna linia poleceń z cmdline; dla wątków jądra "[nazwa]".
    pub cmdline: String,
    /// Jednoliterowy stan: R S D Z T t W X I.
    pub state: char,
    /// Efektywny uid właściciela (druga liczba w Uid: ze status).
    pub uid: Option<u32>,
    pub nice: i32,
    pub priority: i32,
    pub threads: u64,
    pub utime_ticks: u64,
    pub stime_ticks: u64,
    pub starttime_ticks: u64,
    pub vsize_bytes: u64,
    pub rss_bytes: u64,
}

impl Process {
    pub fn cpu_ticks(&self) -> u64 {
        self.utime_ticks.saturating_add(self.stime_ticks)
    }

    /// Średnie zużycie CPU od startu procesu, w procentach jednego
    /// rdzenia (wielowątkowy może przekroczyć 100). `uptime_secs`
    /// to czas pracy systemu z /proc/uptime.
    pub fn cpu_percent(&self, uptime_secs: f64, clk_tck: u64) -> f64 {
        if clk_tck == 0 {
            return 0.0;
        }
        let cpu_secs = self.cpu_ticks() as f64 / clk_tck as f64;
        let started_ago = uptime_secs - self.starttime_ticks as f64 / clk_tck as f64;
        if started_ago <= 0.0 {
            return 0.0;
        }
        cpu_secs / started_ago * 100.0
    }

    pub fn is_own(&self, euid: u32) -> bool {
        self.uid == Some(euid)
    }
}

/// Parsuje /proc/<pid>/stat. comm stoi w nawiasach i może zawierać
/// spacje oraz nawiasy, więc tniemy na pierwszym '(' i ostatnim ')'.
pub fn parse_stat(text: &str) -> Result<Process, String> {
    let open = text.find('(').ok_or("stat: brak '(' przy comm")?;
    let close = text.rfind(')').ok_or("stat: brak ')' przy comm")?;
    if close < open {
        return Err("stat: nawiasy comm w złej kolejności".into());
    }
    let pid: i32 = text[..open]
        .trim()
        .parse()
        .map_err(|_| "stat: zły pid".to_string())?;
    let name = text[open + 1..close].to_string();
    let rest: Vec<&str> = text[close + 1..].split_whitespace().collect();
    // rest[i] to pole numer i+3 z man proc_pid_stat:
    // state=3, ppid=4, utime=14, stime=15, priority=18, nice=19,
    // num_threads=20, starttime=22, vsize=23, rss=24 (w stronach).
    let field = |n: usize| -> Result<&str, String> {
        rest.get(n - 3)
            .copied()
            .ok_or_else(|| format!("stat: brak pola {n}"))
    };
    let num = |n: usize| -> Result<i64, String> {
        field(n)?
            .parse()
            .map_err(|_| format!("stat: pole {n} nie jest liczbą"))
    };
    let state = field(3)?.chars().next().ok_or("stat: pusty stan")?;
    Ok(Process {
        pid,
        ppid: num(4)? as i32,
        name: name.clone(),
        cmdline: format!("[{name}]"),
        state,
        uid: None,
        nice: num(19)? as i32,
        priority: num(18)? as i32,
        threads: num(20)?.max(0) as u64,
        utime_ticks: num(14)?.max(0) as u64,
        stime_ticks: num(15)?.max(0) as u64,
        starttime_ticks: num(22)?.max(0) as u64,
        vsize_bytes: num(23)?.max(0) as u64,
        rss_bytes: (num(24)?.max(0) as u64).saturating_mul(crate::sys::page_size()),
    })
}

/// Uzupełnia proces danymi z /proc/<pid>/status: efektywny uid
/// i VmRSS (dokładniejsze niż rss w stronach ze stat).
pub fn apply_status(proc_: &mut Process, text: &str) {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let mut it = rest.split_whitespace();
            let _real = it.next();
            if let Some(eff) = it.next().and_then(|v| v.parse::<u32>().ok()) {
                proc_.uid = Some(eff);
            }
        } else if let Some(rest) = line.strip_prefix("VmRSS:") {
            if let Some(kb) = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
            {
                proc_.rss_bytes = kb.saturating_mul(1024);
            }
        } else if let Some(rest) = line.strip_prefix("Threads:") {
            if let Some(n) = rest.trim().parse::<u64>().ok() {
                proc_.threads = n;
            }
        }
    }
}

/// cmdline jest rozdzielone NUL-ami i zwykle kończy się NUL-em.
/// Puste (wątek jądra, zombie) zostawia "[nazwa]" ze stat.
pub fn apply_cmdline(proc_: &mut Process, raw: &[u8]) {
    let parts: Vec<String> = raw
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    if !parts.is_empty() {
        proc_.cmdline = parts.join(" ");
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemInfo {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

pub fn parse_meminfo(text: &str) -> MemInfo {
    let mut info = MemInfo::default();
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let (Some(key), Some(val)) = (it.next(), it.next()) else {
            continue;
        };
        let kb: u64 = val.parse().unwrap_or(0);
        match key {
            "MemTotal:" => info.total_bytes = kb.saturating_mul(1024),
            "MemAvailable:" => info.available_bytes = kb.saturating_mul(1024),
            _ => {}
        }
    }
    info
}

/// /proc/loadavg: "0.42 0.31 0.25 2/345 12345".
pub fn parse_loadavg(text: &str) -> Option<(f64, f64, f64)> {
    let mut it = text.split_whitespace();
    Some((
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    ))
}

/// /proc/uptime: "123456.78 98765.43" — pierwsza liczba to sekundy
/// pracy systemu.
pub fn parse_uptime(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub processes: Vec<Process>,
    pub mem: MemInfo,
    pub loadavg: Option<(f64, f64, f64)>,
    pub uptime_secs: f64,
    pub clk_tck: u64,
}

impl Snapshot {
    pub fn cpu_percent(&self, p: &Process) -> f64 {
        p.cpu_percent(self.uptime_secs, self.clk_tck)
    }
    pub fn mem_percent(&self, p: &Process) -> f64 {
        if self.mem.total_bytes == 0 {
            0.0
        } else {
            p.rss_bytes as f64 / self.mem.total_bytes as f64 * 100.0
        }
    }
    pub fn find(&self, pid: i32) -> Option<&Process> {
        self.processes.iter().find(|p| p.pid == pid)
    }
}

/// Czyta jeden proces z katalogu proc_root/<pid>. Proces, który
/// zniknął w trakcie czytania, daje Err — wołający go pomija.
pub fn read_process(proc_root: &Path, pid: i32) -> Result<Process, String> {
    let dir = proc_root.join(pid.to_string());
    let stat = std::fs::read_to_string(dir.join("stat")).map_err(|e| format!("pid {pid}: {e}"))?;
    let mut proc_ = parse_stat(&stat)?;
    if let Ok(status) = std::fs::read_to_string(dir.join("status")) {
        apply_status(&mut proc_, &status);
    }
    if proc_.uid.is_none() {
        // Brak status (np. hidepid): właściciel katalogu procesu.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if let Ok(meta) = std::fs::metadata(&dir) {
                proc_.uid = Some(meta.uid());
            }
        }
    }
    if let Ok(cmdline) = std::fs::read(dir.join("cmdline")) {
        apply_cmdline(&mut proc_, &cmdline);
    }
    Ok(proc_)
}

/// Pełny snapshot z proc_root (zwykle /proc; parametr pozwala
/// testować na fixture'ach i czytać procfs z innego miejsca).
pub fn read_snapshot(proc_root: &Path) -> Result<Snapshot, String> {
    let entries =
        std::fs::read_dir(proc_root).map_err(|e| format!("{}: {e}", proc_root.display()))?;
    let mut processes = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(pid) = name.parse::<i32>() else {
            continue;
        };
        if pid <= 0 {
            continue;
        }
        // Proces mógł zniknąć między listowaniem a czytaniem — pomiń.
        if let Ok(p) = read_process(proc_root, pid) {
            processes.push(p);
        }
    }
    processes.sort_by_key(|p| p.pid);
    let mem = std::fs::read_to_string(proc_root.join("meminfo"))
        .map(|t| parse_meminfo(&t))
        .unwrap_or_default();
    let loadavg = std::fs::read_to_string(proc_root.join("loadavg"))
        .ok()
        .and_then(|t| parse_loadavg(&t));
    let uptime_secs = std::fs::read_to_string(proc_root.join("uptime"))
        .ok()
        .and_then(|t| parse_uptime(&t))
        .unwrap_or(0.0);
    Ok(Snapshot {
        processes,
        mem,
        loadavg,
        uptime_secs,
        clk_tck: crate::sys::clk_tck(),
    })
}

pub fn default_proc_root() -> PathBuf {
    PathBuf::from("/proc")
}

// ---------- drzewo procesów ----------

#[derive(Debug, Clone, PartialEq)]
pub struct TreeNode {
    pub pid: i32,
    pub children: Vec<TreeNode>,
}

/// Buduje las drzew z listy procesów. Korzeniem jest proces, którego
/// rodzic nie występuje na liście (ppid 0, sierota, rodzic odfiltrowany)
/// albo który jest własnym rodzicem. Cykle w danych (nie powinny się
/// zdarzyć w /proc) nie zapętlają budowy: odwiedzone pidy nie wchodzą
/// drugi raz. Dzieci i korzenie są posortowane po pid.
pub fn build_tree(processes: &[Process]) -> Vec<TreeNode> {
    let known: HashSet<i32> = processes.iter().map(|p| p.pid).collect();
    let mut children_of: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    let mut roots: Vec<i32> = Vec::new();
    for p in processes {
        if p.ppid == p.pid || !known.contains(&p.ppid) {
            roots.push(p.pid);
        } else {
            children_of.entry(p.ppid).or_default().push(p.pid);
        }
    }
    roots.sort_unstable();
    roots.dedup();
    for kids in children_of.values_mut() {
        kids.sort_unstable();
        kids.dedup();
    }
    fn build(
        pid: i32,
        children_of: &BTreeMap<i32, Vec<i32>>,
        visited: &mut HashSet<i32>,
    ) -> TreeNode {
        visited.insert(pid);
        let mut children = Vec::new();
        if let Some(kids) = children_of.get(&pid) {
            for kid in kids {
                if !visited.contains(kid) {
                    children.push(build(*kid, children_of, visited));
                }
            }
        }
        TreeNode { pid, children }
    }
    let mut visited = HashSet::new();
    let mut forest = Vec::new();
    for root in roots {
        if !visited.contains(&root) {
            forest.push(build(root, &children_of, &mut visited));
        }
    }
    // Procesy uwięzione w cyklu bez korzenia: pokaż je jako korzenie,
    // żeby nic nie zniknęło z widoku.
    let mut leftover: Vec<i32> = known
        .iter()
        .copied()
        .filter(|pid| !visited.contains(pid))
        .collect();
    leftover.sort_unstable();
    for pid in leftover {
        if !visited.contains(&pid) {
            forest.push(build(pid, &children_of, &mut visited));
        }
    }
    forest
}

/// Poddrzewo od podanego pid (None, gdy pid nie ma na liście).
pub fn subtree(processes: &[Process], root_pid: i32) -> Option<TreeNode> {
    fn find(node: &TreeNode, pid: i32) -> Option<TreeNode> {
        if node.pid == pid {
            return Some(node.clone());
        }
        node.children.iter().find_map(|c| find(c, pid))
    }
    build_tree(processes)
        .iter()
        .find_map(|root| find(root, root_pid))
}

/// Renderuje drzewo tekstowo: "pid nazwa" z gałęziami ├─ └─ │.
pub fn render_tree(nodes: &[TreeNode], by_pid: &HashMap<i32, &Process>) -> String {
    let mut out = String::new();
    fn line(out: &mut String, by_pid: &HashMap<i32, &Process>, pid: i32) {
        match by_pid.get(&pid) {
            Some(p) => out.push_str(&format!("{} {}\n", p.pid, p.cmdline)),
            None => out.push_str(&format!("{pid} ?\n")),
        }
    }
    fn walk(
        out: &mut String,
        node: &TreeNode,
        by_pid: &HashMap<i32, &Process>,
        prefix: &str,
        is_last: bool,
        is_root: bool,
    ) {
        if is_root {
            line(out, by_pid, node.pid);
        } else {
            out.push_str(prefix);
            out.push_str(if is_last { "└─ " } else { "├─ " });
            line(out, by_pid, node.pid);
        }
        let child_prefix = if is_root {
            String::new()
        } else if is_last {
            format!("{prefix}   ")
        } else {
            format!("{prefix}│  ")
        };
        let n = node.children.len();
        for (i, child) in node.children.iter().enumerate() {
            walk(out, child, by_pid, &child_prefix, i + 1 == n, false);
        }
    }
    for root in nodes {
        walk(&mut out, root, by_pid, "", true, true);
    }
    out
}

// ---------- sortowanie i JSON ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Pid,
    Cpu,
    Mem,
    Name,
}

impl SortKey {
    pub fn parse(text: &str) -> Result<SortKey, String> {
        match text {
            "pid" => Ok(SortKey::Pid),
            "cpu" => Ok(SortKey::Cpu),
            "mem" | "rss" => Ok(SortKey::Mem),
            "name" => Ok(SortKey::Name),
            other => Err(format!("zły klucz sortowania {other} (pid|cpu|mem|name)")),
        }
    }
}

pub fn sort_processes(snap: &Snapshot, processes: &mut [Process], key: SortKey) {
    match key {
        SortKey::Pid => processes.sort_by_key(|p| p.pid),
        SortKey::Name => {
            processes.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.pid.cmp(&b.pid)))
        }
        SortKey::Mem => processes.sort_by(|a, b| {
            b.rss_bytes
                .cmp(&a.rss_bytes)
                .then_with(|| a.pid.cmp(&b.pid))
        }),
        SortKey::Cpu => processes.sort_by(|a, b| {
            snap.cpu_percent(b)
                .partial_cmp(&snap.cpu_percent(a))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.pid.cmp(&b.pid))
        }),
    }
}

pub fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for ch in text.chars() {
        match ch {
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

pub fn process_json(snap: &Snapshot, p: &Process) -> String {
    format!(
        "{{\"pid\":{},\"ppid\":{},\"name\":\"{}\",\"cmdline\":\"{}\",\"state\":\"{}\",\"uid\":{},\"nice\":{},\"priority\":{},\"threads\":{},\"cpu_percent\":{:.2},\"mem_percent\":{:.2},\"rss_bytes\":{},\"vsize_bytes\":{},\"utime_ticks\":{},\"stime_ticks\":{},\"starttime_ticks\":{}}}",
        p.pid,
        p.ppid,
        json_escape(&p.name),
        json_escape(&p.cmdline),
        p.state,
        p.uid.map(|u| u.to_string()).unwrap_or_else(|| "null".into()),
        p.nice,
        p.priority,
        p.threads,
        snap.cpu_percent(p),
        snap.mem_percent(p),
        p.rss_bytes,
        p.vsize_bytes,
        p.utime_ticks,
        p.stime_ticks,
        p.starttime_ticks,
    )
}

/// Snapshot top jako JSON: podsumowanie systemu + lista procesów.
pub fn snapshot_json(snap: &Snapshot, processes: &[Process]) -> String {
    let load = match snap.loadavg {
        Some((a, b, c)) => format!("[{a:.2},{b:.2},{c:.2}]"),
        None => "null".to_string(),
    };
    let items: Vec<String> = processes.iter().map(|p| process_json(snap, p)).collect();
    format!(
        "{{\"uptime_secs\":{:.2},\"loadavg\":{},\"mem_total_bytes\":{},\"mem_available_bytes\":{},\"process_count\":{},\"processes\":[{}]}}\n",
        snap.uptime_secs,
        load,
        snap.mem.total_bytes,
        snap.mem.available_bytes,
        snap.processes.len(),
        items.join(",")
    )
}

// ---------- sygnały i zasady bezpieczeństwa ----------

/// Nazwa albo numer sygnału: TERM, SIGTERM, 15. Zwraca numer.
pub fn parse_signal(text: &str) -> Result<i32, String> {
    if let Ok(n) = text.parse::<i32>() {
        if (1..=31).contains(&n) {
            return Ok(n);
        }
        return Err(format!("sygnał {n} poza zakresem 1..31"));
    }
    let name = text
        .trim()
        .to_ascii_uppercase()
        .strip_prefix("SIG")
        .map(|s| s.to_string())
        .unwrap_or_else(|| text.trim().to_ascii_uppercase());
    let n = match name.as_str() {
        "HUP" => 1,
        "INT" => 2,
        "QUIT" => 3,
        "ILL" => 4,
        "TRAP" => 5,
        "ABRT" | "IOT" => 6,
        "BUS" => 7,
        "FPE" => 8,
        "KILL" => 9,
        "USR1" => 10,
        "SEGV" => 11,
        "USR2" => 12,
        "PIPE" => 13,
        "ALRM" => 14,
        "TERM" => 15,
        "STKFLT" => 16,
        "CHLD" | "CLD" => 17,
        "CONT" => 18,
        "STOP" => 19,
        "TSTP" => 20,
        "TTIN" => 21,
        "TTOU" => 22,
        "URG" => 23,
        "XCPU" => 24,
        "XFSZ" => 25,
        "VTALRM" => 26,
        "PROF" => 27,
        "WINCH" => 28,
        "IO" | "POLL" | "LOST" => 29,
        "PWR" => 30,
        "SYS" | "UNUSED" => 31,
        _ => return Err(format!("nieznany sygnał {text}")),
    };
    Ok(n)
}

pub fn signal_name(n: i32) -> String {
    let name = match n {
        1 => "HUP",
        2 => "INT",
        3 => "QUIT",
        4 => "ILL",
        5 => "TRAP",
        6 => "ABRT",
        7 => "BUS",
        8 => "FPE",
        9 => "KILL",
        10 => "USR1",
        11 => "SEGV",
        12 => "USR2",
        13 => "PIPE",
        14 => "ALRM",
        15 => "TERM",
        16 => "STKFLT",
        17 => "CHLD",
        18 => "CONT",
        19 => "STOP",
        20 => "TSTP",
        21 => "TTIN",
        22 => "TTOU",
        23 => "URG",
        24 => "XCPU",
        25 => "XFSZ",
        26 => "VTALRM",
        27 => "PROF",
        28 => "WINCH",
        29 => "IO",
        30 => "PWR",
        31 => "SYS",
        _ => return n.to_string(),
    };
    format!("SIG{name}")
}

/// Zasady wysyłania sygnału: nigdy pid <= 1 (init i grupy procesów),
/// nigdy własny proces; cudzy proces tylko po potwierdzeniu
/// (interaktywnym albo --yes). Root też potwierdza cudze.
pub fn validate_signal_target(
    target: &Process,
    self_pid: i32,
    euid: u32,
    confirmed: bool,
) -> Result<(), String> {
    if target.pid <= 1 {
        return Err(format!(
            "odmawiam: pid {} to init/grupa procesów, nie sygnalizuję",
            target.pid
        ));
    }
    if target.pid == self_pid {
        return Err("odmawiam: to własny proces zlom-proc".into());
    }
    if !target.is_own(euid) && !confirmed {
        return Err(format!(
            "pid {} należy do uid {}, nie do Ciebie (uid {euid}); potwierdź interaktywnie albo dodaj --yes",
            target.pid,
            target
                .uid
                .map(|u| u.to_string())
                .unwrap_or_else(|| "?".into())
        ));
    }
    Ok(())
}

/// Zasady renice: tylko własne procesy (root może cudze), nigdy
/// pid 1, nice w zakresie -20..19. Własny proces wolno renicować.
pub fn validate_renice_target(target: &Process, euid: u32, nice: i32) -> Result<(), String> {
    if !(-20..=19).contains(&nice) {
        return Err(format!("nice {nice} poza zakresem -20..19"));
    }
    if target.pid <= 1 {
        return Err(format!("odmawiam: pid {} to init", target.pid));
    }
    if !target.is_own(euid) && euid != 0 {
        return Err(format!(
            "pid {} należy do uid {}, renice tylko własnych procesów",
            target.pid,
            target
                .uid
                .map(|u| u.to_string())
                .unwrap_or_else(|| "?".into())
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn fixture(pid: i32, ppid: i32, name: &str) -> Process {
        Process {
            pid,
            ppid,
            name: name.into(),
            cmdline: name.into(),
            state: 'S',
            uid: Some(1000),
            nice: 0,
            priority: 20,
            threads: 1,
            utime_ticks: 0,
            stime_ticks: 0,
            starttime_ticks: 0,
            vsize_bytes: 0,
            rss_bytes: 0,
        }
    }

    #[test]
    fn stat_with_spaces_and_parens_in_comm() {
        // comm "(my proc) x" — spacje i nawias w nazwie.
        let text = "4242 ((my proc) x) R 100 4242 4242 0 -1 4194304 1000 0 0 0 150 50 0 0 20 5 3 0 9000 50000000 2500 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0";
        let p = parse_stat(text).unwrap();
        assert_eq!(p.pid, 4242);
        assert_eq!(p.name, "(my proc) x");
        assert_eq!(p.state, 'R');
        assert_eq!(p.ppid, 100);
        assert_eq!(p.utime_ticks, 150);
        assert_eq!(p.stime_ticks, 50);
        assert_eq!(p.priority, 20);
        assert_eq!(p.nice, 5);
        assert_eq!(p.threads, 3);
        assert_eq!(p.starttime_ticks, 9000);
        assert_eq!(p.vsize_bytes, 50_000_000);
        assert_eq!(p.rss_bytes, 2500 * crate::sys::page_size());
    }

    #[test]
    fn stat_rejects_garbage() {
        assert!(parse_stat("").is_err());
        assert!(parse_stat("1 (init) S").is_err());
        assert!(parse_stat("abc (x) S 0").is_err());
    }

    #[test]
    fn status_and_cmdline() {
        let mut p = fixture(7, 1, "zlom");
        apply_status(
            &mut p,
            "Name:\tzlom\nUid:\t1000\t1001\t1000\t1000\nVmRSS:\t  2048 kB\nThreads:\t4\n",
        );
        assert_eq!(p.uid, Some(1001));
        assert_eq!(p.rss_bytes, 2048 * 1024);
        assert_eq!(p.threads, 4);
        apply_cmdline(&mut p, b"zlom\0-c\0echo hi\0");
        assert_eq!(p.cmdline, "zlom -c echo hi");
        // puste cmdline (wątek jądra) nie kasuje "[nazwa]"
        let mut k = fixture(2, 0, "kthreadd");
        k.cmdline = "[kthreadd]".into();
        apply_cmdline(&mut k, b"");
        assert_eq!(k.cmdline, "[kthreadd]");
    }

    #[test]
    fn meminfo_loadavg_uptime() {
        let mem = parse_meminfo(
            "MemTotal:       16384000 kB\nMemFree: 1 kB\nMemAvailable:    8192000 kB\n",
        );
        assert_eq!(mem.total_bytes, 16384000 * 1024);
        assert_eq!(mem.available_bytes, 8192000 * 1024);
        assert_eq!(
            parse_loadavg("0.42 0.31 0.25 2/345 123"),
            Some((0.42, 0.31, 0.25))
        );
        assert_eq!(parse_uptime("1234.50 999.0"), Some(1234.50));
        assert_eq!(parse_loadavg("x"), None);
    }

    #[test]
    fn tree_roots_orphans_and_cycle() {
        let procs = vec![
            fixture(1, 0, "init"),
            fixture(10, 1, "shell"),
            fixture(11, 10, "editor"),
            fixture(12, 10, "sleep"),
            fixture(99, 555, "orphan"), // rodzic nie istnieje
            fixture(50, 51, "cycle-a"),
            fixture(51, 50, "cycle-b"),
        ];
        let forest = build_tree(&procs);
        let root_pids: Vec<i32> = forest.iter().map(|n| n.pid).collect();
        assert!(root_pids.contains(&1), "{root_pids:?}");
        assert!(root_pids.contains(&99), "{root_pids:?}");
        // cykl nie znika i nie zapętla
        assert!(root_pids.contains(&50) || root_pids.contains(&51));
        let init = forest.iter().find(|n| n.pid == 1).unwrap();
        assert_eq!(init.children[0].pid, 10);
        let shell = &init.children[0];
        assert_eq!(
            shell.children.iter().map(|c| c.pid).collect::<Vec<_>>(),
            vec![11, 12]
        );
        let sub = subtree(&procs, 10).unwrap();
        assert_eq!(sub.children.len(), 2);
        assert!(subtree(&procs, 12345).is_none());
        let by_pid: HashMap<i32, &Process> = procs.iter().map(|p| (p.pid, p)).collect();
        let text = render_tree(&forest, &by_pid);
        assert!(text.contains("1 init"), "{text}");
        assert!(text.contains("├─ 11 editor"), "{text}");
        assert!(text.contains("└─ 12 sleep"), "{text}");
    }

    #[test]
    fn signal_parsing() {
        assert_eq!(parse_signal("TERM").unwrap(), 15);
        assert_eq!(parse_signal("SIGKILL").unwrap(), 9);
        assert_eq!(parse_signal("usr1").unwrap(), 10);
        assert_eq!(parse_signal("2").unwrap(), 2);
        assert!(parse_signal("0").is_err());
        assert!(parse_signal("32").is_err());
        assert!(parse_signal("NOPE").is_err());
        assert_eq!(signal_name(15), "SIGTERM");
    }

    #[test]
    fn signal_safety_rules() {
        let own = fixture(100, 1, "mine");
        let mut other = fixture(200, 1, "theirs");
        other.uid = Some(0);
        let init = fixture(1, 0, "init");
        assert!(validate_signal_target(&own, 999, 1000, false).is_ok());
        assert!(validate_signal_target(&other, 999, 1000, false).is_err());
        assert!(validate_signal_target(&other, 999, 1000, true).is_ok());
        assert!(validate_signal_target(&init, 999, 0, true).is_err());
        assert!(validate_signal_target(&own, 100, 1000, true).is_err());
        // renice: tylko własne, zakres, nie init
        assert!(validate_renice_target(&own, 1000, 10).is_ok());
        assert!(validate_renice_target(&other, 1000, 10).is_err());
        assert!(validate_renice_target(&other, 0, 10).is_ok());
        assert!(validate_renice_target(&own, 1000, 20).is_err());
        assert!(validate_renice_target(&init, 0, 0).is_err());
    }

    #[test]
    fn cpu_percent_and_json_escape() {
        let mut p = fixture(5, 1, "busy");
        p.utime_ticks = 500; // 5 s przy 100 Hz
        p.starttime_ticks = 1000; // start w 10 s uptime
        assert!((p.cpu_percent(20.0, 100) - 50.0).abs() < 0.001);
        assert_eq!(p.cpu_percent(5.0, 100), 0.0);
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }
}
