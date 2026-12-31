//! zlom-proc — menedżer procesów: lista i drzewo z /proc, snapshot
//! top, start/stop/kill, priorytety nice/renice, usługi użytkownika
//! (systemctl --user) z wykrywaniem menedżera i --dry-run oraz
//! rdzeń MOULD obok rdzenia Rust (`mould check|info|emit|run`).

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zlom_proc::procfs::{self, Process, Snapshot, SortKey, TreeNode};
use zlom_proc::service::{self, Action, Scope};
use zlom_proc::sys;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() {
    println!(
        "zlom-proc {VERSION} — menedżer procesów (rdzeń Rust + rdzeń MOULD)

LISTA I PODGLĄD:
  zlom-proc [list] [--user] [--sort pid|cpu|mem|name] [--limit N] [--json]
  zlom-proc tree [--pid PID] [--user] [--json]
  zlom-proc top [--sort cpu|mem|pid|name] [--limit N] [--json]
  zlom-proc show <pid> [--json]
  --user: tylko własne procesy. --limit 0: bez limitu.
  top to jednorazowy snapshot (nie interaktywny); %CPU jest
  średnią od startu procesu. --proc KATALOG czyta procfs
  z innego miejsca niż /proc.

START / STOP / KILL:
  zlom-proc start [--nice N] [--wait] [--log PLIK] [--dry-run] -- <polecenie> [args...]
  zlom-proc nice <N> [--wait] [--log PLIK] -- <polecenie> [args...]
  Domyślnie start uruchamia w tle (nowa sesja, wyjście do /dev/null
  albo --log) i wypisuje pid. --wait czeka i zwraca kod wyjścia.
  zlom-proc stop [--timeout SEK] [--force] [--yes] [--dry-run] <pid>...
  stop wysyła SIGTERM i czeka (domyślnie 5 s); --force po czasie
  dobija SIGKILL.
  zlom-proc kill [-s SYGNAŁ|-SYGNAŁ] [--yes] [--dry-run] <pid>...
  Zasady: nigdy pid 1 ani własny proces; cudzy proces tylko po
  potwierdzeniu (interaktywnie albo --yes).

PRIORYTETY (tylko własne procesy, nice -20..19):
  zlom-proc renice <pid> <nice> [--dry-run]
  Obniżenie nice poniżej bieżącego zwykle wymaga roota.

USŁUGI (domyślnie usługi użytkownika):
  zlom-proc service list|status|start|stop|restart|enable|disable|is-active [nazwa]
                     [--user|--system] [--yes] [--dry-run]
  zlom-proc service detect
  Wykrywa działające systemd (systemctl --user) albo SysV (service);
  bez menedżera usług mówi to wprost. Akcje zmieniające usługę
  systemową wymagają potwierdzenia albo --yes. --dry-run tylko
  pokazuje polecenie, które by się wykonało.

RDZEŃ MOULD:
  zlom-proc mould check|info|emit|run <plik.mould>

  -h, --help     ta pomoc
  -V, --version  wersja
Kody wyjścia: 0 sukces, 1 błąd, 2 błąd użycia."
    );
}

fn fail(msg: String) -> ! {
    eprintln!("zlom-proc: {msg}");
    std::process::exit(1);
}

fn usage_fail(msg: String) -> ! {
    eprintln!("zlom-proc: {msg}\nzobacz: zlom-proc --help");
    std::process::exit(2);
}

#[derive(Default)]
struct Opts {
    pos: Vec<String>,
    json: bool,
    yes: bool,
    dry_run: bool,
    user_only: bool,
    force: bool,
    wait: bool,
    sort: Option<SortKey>,
    limit: Option<usize>,
    proc_root: PathBuf,
    signal: Option<i32>,
    timeout_secs: u64,
    nice: Option<i32>,
    log: Option<PathBuf>,
    scope: Scope,
    pid: Option<i32>,
}

fn parse_opts(cmd: &str, args: &[String]) -> Opts {
    let mut o = Opts {
        proc_root: procfs::default_proc_root(),
        timeout_secs: 5,
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let mut value = |o: &Opts, name: &str| -> String {
            let _ = o;
            i += 1;
            match args.get(i) {
                Some(v) => v.clone(),
                None => usage_fail(format!("{name} wymaga wartości")),
            }
        };
        match arg.as_str() {
            "--" => {
                o.pos.extend_from_slice(&args[i + 1..]);
                break;
            }
            "--json" => o.json = true,
            "--yes" | "-y" => o.yes = true,
            "--dry-run" | "-n" => o.dry_run = true,
            "--user" => {
                o.user_only = true;
                o.scope = Scope::User;
            }
            "--system" => o.scope = Scope::System,
            "--force" => o.force = true,
            "--wait" => o.wait = true,
            "--detach" => o.wait = false,
            "--sort" => {
                let v = value(&o, "--sort");
                o.sort = Some(SortKey::parse(&v).unwrap_or_else(|e| usage_fail(e)));
            }
            "--limit" => {
                let v = value(&o, "--limit");
                o.limit = Some(
                    v.parse()
                        .unwrap_or_else(|_| usage_fail(format!("zły --limit {v}"))),
                );
            }
            "--proc" => {
                let v = value(&o, "--proc");
                o.proc_root = PathBuf::from(v);
            }
            "--signal" | "-s" => {
                let v = value(&o, "--signal");
                o.signal = Some(procfs::parse_signal(&v).unwrap_or_else(|e| usage_fail(e)));
            }
            "--timeout" => {
                let v = value(&o, "--timeout");
                o.timeout_secs = v
                    .parse()
                    .unwrap_or_else(|_| usage_fail(format!("zły --timeout {v}")));
            }
            "--nice" => {
                let v = value(&o, "--nice");
                o.nice = Some(
                    v.parse()
                        .unwrap_or_else(|_| usage_fail(format!("zły --nice {v}"))),
                );
            }
            "--log" => {
                let v = value(&o, "--log");
                o.log = Some(PathBuf::from(v));
            }
            "--pid" => {
                let v = value(&o, "--pid");
                o.pid = Some(
                    v.parse()
                        .unwrap_or_else(|_| usage_fail(format!("zły --pid {v}"))),
                );
            }
            other if other.starts_with('-') && other.len() > 1 => {
                // Ujemna wartość nice to argument, nie flaga/sygnał.
                if matches!(cmd, "renice" | "nice")
                    && other[1..].chars().all(|c| c.is_ascii_digit())
                {
                    o.pos.push(arg.clone());
                    i += 1;
                    continue;
                }
                // kill -9 / kill -KILL / kill -TERM
                match procfs::parse_signal(&other[1..]) {
                    Ok(sig) => o.signal = Some(sig),
                    Err(_) => usage_fail(format!(
                        "nieznana opcja {other} (argumenty polecenia dziecka podaj po --)"
                    )),
                }
            }
            _ => o.pos.push(arg.clone()),
        }
        i += 1;
    }
    o
}

fn snapshot(o: &Opts) -> Snapshot {
    procfs::read_snapshot(&o.proc_root).unwrap_or_else(|e| fail(e))
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn print_table(snap: &Snapshot, processes: &[Process]) {
    println!(
        "{:>7} {:>7} {:>6} {:<2} {:>3} {:>6} {:>6} {:>10} {:>4}  {}",
        "PID", "PPID", "UID", "ST", "NI", "%CPU", "%MEM", "RSS", "THR", "POLECENIE"
    );
    for p in processes {
        println!(
            "{:>7} {:>7} {:>6} {:<2} {:>3} {:>6.1} {:>6.1} {:>10} {:>4}  {}",
            p.pid,
            p.ppid,
            p.uid.map(|u| u.to_string()).unwrap_or_else(|| "?".into()),
            p.state,
            p.nice,
            snap.cpu_percent(p),
            snap.mem_percent(p),
            human_bytes(p.rss_bytes),
            p.threads,
            p.cmdline
        );
    }
}

fn filtered_sorted(
    o: &Opts,
    snap: &Snapshot,
    default_sort: SortKey,
    default_limit: Option<usize>,
) -> Vec<Process> {
    let euid = sys::geteuid();
    let mut processes: Vec<Process> = snap
        .processes
        .iter()
        .filter(|p| !o.user_only || p.is_own(euid))
        .cloned()
        .collect();
    procfs::sort_processes(snap, &mut processes, o.sort.unwrap_or(default_sort));
    let limit = o.limit.or(default_limit);
    if let Some(limit) = limit {
        if limit > 0 {
            processes.truncate(limit);
        }
    }
    processes
}

fn cmd_list(o: &Opts) {
    let snap = snapshot(o);
    let processes = filtered_sorted(o, &snap, SortKey::Pid, None);
    if o.json {
        print!("{}", procfs::snapshot_json(&snap, &processes));
    } else {
        print_table(&snap, &processes);
    }
}

fn cmd_top(o: &Opts) {
    let snap = snapshot(o);
    let processes = filtered_sorted(o, &snap, SortKey::Cpu, Some(20));
    if o.json {
        print!("{}", procfs::snapshot_json(&snap, &processes));
        return;
    }
    let load = match snap.loadavg {
        Some((a, b, c)) => format!("{a:.2} {b:.2} {c:.2}"),
        None => "?".into(),
    };
    let running = snap.processes.iter().filter(|p| p.state == 'R').count();
    let sleeping = snap.processes.iter().filter(|p| p.state == 'S').count();
    let zombie = snap.processes.iter().filter(|p| p.state == 'Z').count();
    println!(
        "zlom-proc top — uptime {:.0} s, load {}, procesów {} (R {}, S {}, Z {})",
        snap.uptime_secs,
        load,
        snap.processes.len(),
        running,
        sleeping,
        zombie
    );
    println!(
        "pamięć: {} całkowitej, {} dostępnej",
        human_bytes(snap.mem.total_bytes),
        human_bytes(snap.mem.available_bytes)
    );
    print_table(&snap, &processes);
}

fn tree_json(snap: &Snapshot, node: &TreeNode, by_pid: &HashMap<i32, &Process>) -> String {
    let children: Vec<String> = node
        .children
        .iter()
        .map(|c| tree_json(snap, c, by_pid))
        .collect();
    let base = match by_pid.get(&node.pid) {
        Some(p) => procfs::process_json(snap, p),
        None => format!("{{\"pid\":{}}}", node.pid),
    };
    // process_json kończy się '}' — dokładamy children przed nim.
    format!(
        "{},\"children\":[{}]}}",
        base.trim_end_matches('}'),
        children.join(",")
    )
}

fn cmd_tree(o: &Opts) {
    let snap = snapshot(o);
    let euid = sys::geteuid();
    let processes: Vec<Process> = snap
        .processes
        .iter()
        .filter(|p| !o.user_only || p.is_own(euid))
        .cloned()
        .collect();
    let forest = match o.pid {
        Some(pid) => match procfs::subtree(&processes, pid) {
            Some(node) => vec![node],
            None => fail(format!("nie ma procesu {pid}")),
        },
        None => procfs::build_tree(&processes),
    };
    let by_pid: HashMap<i32, &Process> = processes.iter().map(|p| (p.pid, p)).collect();
    if o.json {
        let items: Vec<String> = forest
            .iter()
            .map(|n| tree_json(&snap, n, &by_pid))
            .collect();
        println!("[{}]", items.join(","));
    } else {
        print!("{}", procfs::render_tree(&forest, &by_pid));
    }
}

fn cmd_show(o: &Opts) {
    let pid: i32 = match o.pos.first() {
        Some(v) => v
            .parse()
            .unwrap_or_else(|_| usage_fail(format!("zły pid {v}"))),
        None => usage_fail("show wymaga pid".into()),
    };
    let snap = snapshot(o);
    let Some(p) = snap.find(pid) else {
        fail(format!("nie ma procesu {pid}"));
    };
    if o.json {
        println!("{}", procfs::process_json(&snap, p));
        return;
    }
    println!("pid:      {}", p.pid);
    println!("ppid:     {}", p.ppid);
    println!("nazwa:    {}", p.name);
    println!("polecenie: {}", p.cmdline);
    println!("stan:     {}", p.state);
    println!(
        "uid:      {}",
        p.uid.map(|u| u.to_string()).unwrap_or_else(|| "?".into())
    );
    println!("nice:     {} (priorytet {})", p.nice, p.priority);
    println!("wątki:    {}", p.threads);
    println!("%CPU:     {:.1} (średnia od startu)", snap.cpu_percent(p));
    println!(
        "RSS:      {} ({:.1}% pamięci)",
        human_bytes(p.rss_bytes),
        snap.mem_percent(p)
    );
    println!("VSZ:      {}", human_bytes(p.vsize_bytes));
}

fn confirm(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{question} [t/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "t" | "tak" | "y" | "yes"
    )
}

/// Wczytuje cel sygnału i sprawdza zasady: pid 1/własny proces
/// odrzucane zawsze, cudzy wymaga --yes albo potwierdzenia
/// (przy --dry-run nic się nie wysyła, więc potwierdzenie zbędne).
fn signal_target(o: &Opts, pid: i32, sig: i32) -> Process {
    if pid <= 1 {
        fail(format!(
            "odmawiam: pid {pid} to init/grupa procesów, nie sygnalizuję"
        ));
    }
    if pid == std::process::id() as i32 {
        fail("odmawiam: to własny proces zlom-proc".into());
    }
    let target = procfs::read_process(&o.proc_root, pid)
        .unwrap_or_else(|e| fail(format!("nie ma procesu {pid} ({e})")));
    let euid = sys::geteuid();
    let mut confirmed = o.yes || o.dry_run;
    if !target.is_own(euid) && !confirmed {
        confirmed = confirm(&format!(
            "pid {} ({}) należy do uid {}, nie do Ciebie. Wysłać {}?",
            target.pid,
            target.cmdline,
            target
                .uid
                .map(|u| u.to_string())
                .unwrap_or_else(|| "?".into()),
            procfs::signal_name(sig)
        ));
    }
    if let Err(e) =
        procfs::validate_signal_target(&target, std::process::id() as i32, euid, confirmed)
    {
        fail(e);
    }
    target
}

fn send_signal(o: &Opts, target: &Process, sig: i32) {
    if o.dry_run {
        println!(
            "dry-run: wysłałbym {} do pid {} ({})",
            procfs::signal_name(sig),
            target.pid,
            target.cmdline
        );
        return;
    }
    match sys::kill(target.pid, sig) {
        Ok(()) => println!(
            "wysłano {} do pid {} ({})",
            procfs::signal_name(sig),
            target.pid,
            target.cmdline
        ),
        Err(e) => fail(format!("kill pid {}: {}", target.pid, sys::errno_text(e))),
    }
}

fn parse_pids(o: &Opts, cmd: &str) -> Vec<i32> {
    if o.pos.is_empty() {
        usage_fail(format!("{cmd} wymaga co najmniej jednego pid"));
    }
    o.pos
        .iter()
        .map(|v| {
            v.parse::<i32>()
                .unwrap_or_else(|_| usage_fail(format!("zły pid {v}")))
        })
        .collect()
}

fn cmd_kill(o: &Opts) {
    let sig = o.signal.unwrap_or(15);
    for pid in parse_pids(o, "kill") {
        let target = signal_target(o, pid, sig);
        send_signal(o, &target, sig);
    }
}

fn process_gone(o: &Opts, pid: i32) -> bool {
    match procfs::read_process(&o.proc_root, pid) {
        Ok(p) => p.state == 'Z',
        Err(_) => true,
    }
}

fn cmd_stop(o: &Opts) {
    for pid in parse_pids(o, "stop") {
        let target = signal_target(o, pid, 15);
        send_signal(o, &target, 15);
        if o.dry_run {
            continue;
        }
        let deadline = Instant::now() + Duration::from_secs(o.timeout_secs);
        let mut gone = process_gone(o, pid);
        while !gone && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            gone = process_gone(o, pid);
        }
        if gone {
            println!("pid {pid} zatrzymany");
            continue;
        }
        if !o.force {
            fail(format!(
                "pid {pid} nadal działa po {} s SIGTERM (dodaj --force, żeby dobić SIGKILL)",
                o.timeout_secs
            ));
        }
        // Przed SIGKILL sprawdzamy cel jeszcze raz: pid mógł zostać
        // w międzyczasie przejęty przez inny proces.
        let target = signal_target(o, pid, 9);
        send_signal(o, &target, 9);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !process_gone(o, pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        if process_gone(o, pid) {
            println!("pid {pid} zatrzymany (SIGKILL)");
        } else {
            fail(format!("pid {pid} nadal działa po SIGKILL"));
        }
    }
}

fn cmd_renice(o: &Opts) {
    let (pid, nice) = match (o.pos.first(), o.pos.get(1), o.nice) {
        (Some(p), Some(n), _) => (
            p.parse::<i32>()
                .unwrap_or_else(|_| usage_fail(format!("zły pid {p}"))),
            n.parse::<i32>()
                .unwrap_or_else(|_| usage_fail(format!("zły nice {n}"))),
        ),
        (Some(p), None, Some(n)) => (
            p.parse::<i32>()
                .unwrap_or_else(|_| usage_fail(format!("zły pid {p}"))),
            n,
        ),
        _ => usage_fail("renice wymaga: renice <pid> <nice>".into()),
    };
    let target = procfs::read_process(&o.proc_root, pid)
        .unwrap_or_else(|e| fail(format!("nie ma procesu {pid} ({e})")));
    if let Err(e) = procfs::validate_renice_target(&target, sys::geteuid(), nice) {
        fail(e);
    }
    if o.dry_run {
        println!(
            "dry-run: ustawiłbym nice pid {} ({}) z {} na {}",
            target.pid, target.cmdline, target.nice, nice
        );
        return;
    }
    match sys::setpriority(pid, nice) {
        Ok(()) => {
            let now = sys::getpriority(pid).unwrap_or(nice);
            println!(
                "pid {} ({}): nice {} -> {}",
                target.pid, target.cmdline, target.nice, now
            );
        }
        Err(e) => fail(format!(
            "renice pid {pid} na {nice}: {} (obniżenie nice zwykle wymaga roota)",
            sys::errno_text(e)
        )),
    }
}

fn cmd_start(o: &Opts, nice_override: Option<i32>) {
    let nice = nice_override.or(o.nice);
    if let Some(n) = nice {
        if !(-20..=19).contains(&n) {
            usage_fail(format!("nice {n} poza zakresem -20..19"));
        }
    }
    let Some((program, args)) = o.pos.split_first() else {
        usage_fail("start wymaga polecenia po --".into());
    };
    if o.dry_run {
        println!(
            "dry-run: uruchomiłbym {}{}",
            service::shell_join(&o.pos),
            nice.map(|n| format!(" z nice {n}")).unwrap_or_default()
        );
        return;
    }
    let mut cmd = Command::new(program);
    cmd.args(args);
    if o.wait {
        cmd.stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
    } else {
        cmd.stdin(Stdio::null());
        match &o.log {
            Some(path) => {
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .unwrap_or_else(|e| fail(format!("--log {}: {e}", path.display())));
                let err_file = file
                    .try_clone()
                    .unwrap_or_else(|e| fail(format!("--log: {e}")));
                cmd.stdout(Stdio::from(file)).stderr(Stdio::from(err_file));
            }
            None => {
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let detach = !o.wait;
        // SAFETY: pre_exec działa w dziecku po fork, przed exec;
        // wołamy tylko setsid/setpriority (async-signal-safe).
        unsafe {
            cmd.pre_exec(move || {
                if detach {
                    sys::setsid()?;
                }
                if let Some(n) = nice {
                    sys::setpriority(0, n).map_err(|e| std::io::Error::from_raw_os_error(e))?;
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    if nice.is_some() || !o.wait {
        fail("start z nice/detach wymaga uniksa (Linux/Android)".into());
    }
    let mut child = cmd.spawn().unwrap_or_else(|e| {
        fail(format!(
            "nie mogę uruchomić {}: {e}{}",
            service::shell_join(&o.pos),
            if nice.map(|n| n < 0).unwrap_or(false) {
                " (ujemny nice zwykle wymaga roota)"
            } else {
                ""
            }
        ))
    });
    if o.wait {
        match child.wait() {
            Ok(status) => {
                if let Some(code) = status.code() {
                    std::process::exit(code);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    if let Some(sig) = status.signal() {
                        std::process::exit(128 + sig);
                    }
                }
                std::process::exit(1);
            }
            Err(e) => fail(format!("czekanie na dziecko: {e}")),
        }
    } else {
        println!("pid {}: {}", child.id(), service::shell_join(&o.pos));
        // Dziecko w nowej sesji żyje dalej po naszym wyjściu.
        std::mem::forget(child);
    }
}

fn cmd_service(o: &Opts) {
    let Some(action_text) = o.pos.first() else {
        usage_fail(
            "service wymaga akcji: list|status|start|stop|restart|enable|disable|is-active|detect"
                .into(),
        );
    };
    let manager = service::detect();
    if action_text == "detect" {
        println!("menedżer usług: {}", manager.name());
        match manager {
            service::ServiceManager::Systemd => {
                println!("usługi użytkownika: systemctl --user; systemowe: --system")
            }
            service::ServiceManager::SysV => {
                println!("tylko usługi systemowe (service), wymagany --system")
            }
            service::ServiceManager::None => {
                println!("brak systemd i service — zarządzaj procesami przez start/stop")
            }
        }
        return;
    }
    let action = Action::parse(action_text).unwrap_or_else(|e| usage_fail(e));
    let unit = o.pos.get(1).map(|s| s.as_str());
    let argv = service::build_command(manager, o.scope, action, unit).unwrap_or_else(|e| fail(e));
    if o.dry_run {
        println!("dry-run: {}", service::shell_join(&argv));
        return;
    }
    if o.scope == Scope::System && action.is_mutating() && !o.yes {
        let unit = unit.unwrap_or("");
        if !confirm(&format!(
            "To zmienia usługę systemową {unit} ({}). Kontynuować?",
            service::shell_join(&argv)
        )) {
            fail("anulowano: akcja na usłudze systemowej wymaga potwierdzenia albo --yes".into());
        }
    }
    let status = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .unwrap_or_else(|e| fail(format!("{}: {e}", argv[0])));
    std::process::exit(status.code().unwrap_or(1));
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    zlom_proc::swapsrv_autostart::ensure_for_args(&argv, "zlom-proc");
    let cmd = argv.first().map(|s| s.as_str()).unwrap_or("list");
    match cmd {
        "-h" | "--help" | "help" => {
            usage();
            return;
        }
        "-V" | "--version" | "version" => {
            println!("zlom-proc {VERSION}");
            return;
        }
        _ => {}
    }
    let rest: &[String] = if argv.is_empty() { &[] } else { &argv[1..] };
    if rest
        .iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "-h" || a == "--help")
    {
        usage();
        return;
    }
    let o = parse_opts(cmd, rest);
    match cmd {
        "list" | "ps" => cmd_list(&o),
        "tree" | "pstree" => cmd_tree(&o),
        "top" => cmd_top(&o),
        "show" | "info" => cmd_show(&o),
        "kill" => cmd_kill(&o),
        "stop" => cmd_stop(&o),
        "renice" => cmd_renice(&o),
        "start" => cmd_start(&o, None),
        "nice" => {
            // nice <N> -- polecenie: N to pierwszy argument pozycyjny,
            // reszta to polecenie dziecka.
            let Some((first, _)) = o.pos.split_first() else {
                usage_fail("nice wymaga: nice <N> -- <polecenie>".into());
            };
            let n: i32 = first
                .parse()
                .unwrap_or_else(|_| usage_fail(format!("zły nice {first}")));
            let mut child_opts = o;
            child_opts.pos.remove(0);
            cmd_start(&child_opts, Some(n));
        }
        "service" | "svc" => cmd_service(&o),
        "mould" => match zlom_proc::mould_core::mould_command(&o.pos) {
            Ok(text) => {
                print!("{text}");
                if !text.ends_with('\n') {
                    println!();
                }
            }
            Err(e) => fail(e),
        },
        other => usage_fail(format!("nieznana komenda {other}")),
    }
}
