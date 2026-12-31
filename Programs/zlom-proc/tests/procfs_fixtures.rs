//! Testy integracyjne: snapshot z fixture'owego katalogu procfs,
//! drzewo, sortowanie, JSON oraz smoke testy binarki (help, wersja,
//! odmowa kill pid 1, dry-runy). Prawdziwy /proc nie jest dotykany
//! poza odczytem w smoke liście własnych procesów.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use zlom_proc::procfs::{self, SortKey};

fn stat_line(pid: i32, comm: &str, state: char, ppid: i32, utime: u64, nice: i32) -> String {
    // Pola jak w man proc_pid_stat; liczą się pid, comm, state, ppid,
    // utime(14), stime(15), priority(18), nice(19), threads(20),
    // starttime(22), vsize(23), rss(24).
    format!(
        "{pid} ({comm}) {state} {ppid} {pid} {pid} 0 -1 4194304 100 0 0 0 {utime} 10 0 0 20 {nice} 2 0 5000 10000000 500 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n"
    )
}

fn write_process(root: &Path, pid: i32, comm: &str, ppid: i32, uid: u32, cmdline: &[u8]) {
    let dir = root.join(pid.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("stat"),
        stat_line(pid, comm, 'S', ppid, pid as u64 * 10, 0),
    )
    .unwrap();
    std::fs::write(
        dir.join("status"),
        format!(
            "Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nVmRSS:\t{} kB\nThreads:\t2\n",
            pid * 100
        ),
    )
    .unwrap();
    std::fs::write(dir.join("cmdline"), cmdline).unwrap();
}

fn fixture_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "zlom-proc-fixture-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&root).unwrap();
    write_process(&root, 1, "init", 0, 0, b"/sbin/init\0");
    write_process(&root, 10, "zlom", 1, 1000, b"zlom\0");
    write_process(&root, 11, "sleep", 10, 1000, b"sleep\0 60\0");
    write_process(&root, 12, "weird name", 10, 1000, b"");
    write_process(&root, 99, "orphan", 777, 1000, b"orphan\0--flag\0");
    std::fs::write(
        root.join("meminfo"),
        "MemTotal:       8192000 kB\nMemAvailable:    4096000 kB\n",
    )
    .unwrap();
    std::fs::write(root.join("loadavg"), "0.10 0.20 0.30 1/100 99\n").unwrap();
    std::fs::write(root.join("uptime"), "1000.00 900.00\n").unwrap();
    // Nie-procesowe wpisy procfs mają być pomijane.
    std::fs::create_dir_all(root.join("sys")).unwrap();
    root
}

#[test]
fn snapshot_from_fixture_procfs() {
    let root = fixture_root();
    let snap = procfs::read_snapshot(&root).unwrap();
    assert_eq!(snap.processes.len(), 5);
    assert_eq!(snap.mem.total_bytes, 8192000 * 1024);
    assert_eq!(snap.loadavg, Some((0.10, 0.20, 0.30)));
    assert_eq!(snap.uptime_secs, 1000.0);

    let sleep = snap.find(11).unwrap();
    assert_eq!(sleep.ppid, 10);
    assert_eq!(sleep.uid, Some(1000));
    assert_eq!(sleep.cmdline, "sleep  60");
    assert_eq!(sleep.rss_bytes, 1100 * 1024);
    // puste cmdline -> [nazwa]
    assert_eq!(snap.find(12).unwrap().cmdline, "[weird name]");
    assert!(snap.find(12345).is_none());

    // sortowanie po pamięci malejąco (rss rośnie z pid w fixture)
    let mut sorted = snap.processes.clone();
    procfs::sort_processes(&snap, &mut sorted, SortKey::Mem);
    assert_eq!(sorted[0].pid, 99);
    procfs::sort_processes(&snap, &mut sorted, SortKey::Name);
    assert_eq!(sorted[0].name, "init");

    let json = procfs::snapshot_json(&snap, &snap.processes);
    assert!(json.contains("\"process_count\":5"), "{json}");
    assert!(json.contains("\"pid\":11"), "{json}");
    assert!(json.contains("\"loadavg\":[0.10,0.20,0.30]"), "{json}");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn tree_from_fixture_procfs() {
    let root = fixture_root();
    let snap = procfs::read_snapshot(&root).unwrap();
    let forest = procfs::build_tree(&snap.processes);
    let roots: Vec<i32> = forest.iter().map(|n| n.pid).collect();
    assert_eq!(roots, vec![1, 99]);
    let zlom = &forest[0].children[0];
    assert_eq!(zlom.pid, 10);
    assert_eq!(
        zlom.children.iter().map(|c| c.pid).collect::<Vec<_>>(),
        vec![11, 12]
    );
    let by_pid: HashMap<i32, &procfs::Process> =
        snap.processes.iter().map(|p| (p.pid, p)).collect();
    let text = procfs::render_tree(&forest, &by_pid);
    assert!(text.contains("1 /sbin/init"), "{text}");
    assert!(text.contains("└─ 12 [weird name]"), "{text}");
    assert!(text.contains("99 orphan --flag"), "{text}");
    std::fs::remove_dir_all(&root).ok();
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_zlom-proc"))
}

#[test]
fn cli_help_version_and_safety() {
    let out = bin().arg("--help").output().unwrap();
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("mould check|info|emit|run"), "{help}");
    assert!(help.contains("systemctl --user"), "{help}");

    let out = bin().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("zlom-proc "));

    // kill pid 1 zawsze odmowa, także z --yes
    let out = bin().args(["kill", "--yes", "1"]).output().unwrap();
    assert!(!out.status.success());

    // dry-run startu niczego nie uruchamia
    let out = bin()
        .args(["start", "--dry-run", "--nice", "5", "--", "sleep", "60"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("dry-run"));
}

#[test]
fn cli_list_json_on_fixture() {
    let root = fixture_root();
    let out = bin()
        .args(["list", "--json", "--proc"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\"process_count\":5"), "{text}");

    let out = bin()
        .args(["tree", "--pid", "10", "--proc"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("10 zlom"), "{text}");
    assert!(!text.contains("orphan"), "{text}");
    std::fs::remove_dir_all(&root).ok();
}
