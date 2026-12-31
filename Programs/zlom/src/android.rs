//! Android / flash / serial: bezpieczne wrappery na narzędzia zewnętrzne
//! (adb/fastboot z android-tools, heimdall, usb_modeswitch,
//! putty/plink, picocom/minicom/screen).
//!
//! Zasady bezpieczeństwa (własne urządzenia Armaniego):
//! - flashowanie wymaga jawnego potwierdzenia `--confirm <serial>`
//!   albo wpisania seriala interaktywnie; `--dry-run` tylko pokazuje
//!   komendę i SHA-256 obrazu,
//! - komendy odblokowywania bootloadera, FRP, erase/format i inne
//!   omijające zabezpieczenia są odrzucane (bez bypassów blokad),
//! - partycje fastboot/heimdall tylko z allowlisty,
//! - obraz musi istnieć i być niepusty; jego SHA-256 jest wypisywany
//!   przed flashowaniem.
//!
//! Narzędzia nie są bundlowane jako binarki: instaluje je RDZA
//! (`rdza install android-tools`, indeks Termuxa) albo pkg/apt.
//! Wrapper szuka ich w `$ZLOM_TOOLS_DIR`, PATH, `~/.rdza/bin`
//! i `$PREFIX/bin` (Termux).

use crate::shell::Shell;
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    pub name: &'static str,
    pub binaries: &'static [&'static str],
    pub package: &'static str,
    pub install: &'static str,
    pub desc: &'static str,
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "adb",
        binaries: &["adb", "termux-adb"],
        package: "android-tools",
        install: "rdza install android-tools  (albo: pkg install android-tools)",
        desc: "Android Debug Bridge: urządzenia, instalacja APK, shell, logcat",
    },
    Tool {
        name: "fastboot",
        binaries: &["fastboot", "termux-fastboot"],
        package: "android-tools",
        install: "rdza install android-tools  (albo: pkg install android-tools)",
        desc: "fastboot: flashowanie partycji własnego urządzenia",
    },
    Tool {
        name: "heimdall",
        binaries: &["heimdall"],
        package: "heimdall",
        install: "rdza install heimdall  (albo: apt install heimdall-flash)",
        desc: "Heimdall: flashowanie Samsung (download mode, PIT)",
    },
    Tool {
        name: "usb_modeswitch",
        binaries: &["usb_modeswitch"],
        package: "usb-modeswitch",
        install: "rdza install usb-modeswitch  (albo: apt install usb-modeswitch)",
        desc: "przełączanie modemów USB z trybu pamięci na modem",
    },
    Tool {
        name: "plink",
        binaries: &["plink", "putty"],
        package: "putty",
        install: "rdza install putty  (albo: apt install putty-tools)",
        desc: "PuTTY/plink: SSH i serial (plink -serial)",
    },
    Tool {
        name: "picocom",
        binaries: &["picocom", "minicom", "screen"],
        package: "picocom",
        install: "rdza install picocom  (albo: pkg install picocom)",
        desc: "terminal serial: picocom/minicom/screen",
    },
];

pub fn tool(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

/// Katalogi przeszukiwane poza PATH: $ZLOM_TOOLS_DIR, ~/.rdza/bin,
/// $PREFIX/bin (Termux). Kolejność: jawny katalog wygrywa z PATH,
/// żeby testy i własne buildy miały pierwszeństwo.
pub fn search_dirs(shell: Option<&Shell>) -> Vec<PathBuf> {
    let get = |k: &str| -> Option<String> {
        shell
            .and_then(|s| s.get_var(k).map(|v| v.to_string()))
            .or_else(|| std::env::var(k).ok())
    };
    let mut dirs = Vec::new();
    // Tylko katalogi bezwzględne: względny ZLOM_TOOLS_DIR/HOME/PREFIX
    // zależałby od bieżącego katalogu (podstawione adb/fastboot).
    if let Some(d) = get("ZLOM_TOOLS_DIR") {
        let path = PathBuf::from(d);
        if path.is_absolute() {
            dirs.push(path);
        }
    }
    if let Some(home) = get("HOME") {
        let path = PathBuf::from(home);
        if path.is_absolute() {
            dirs.push(path.join(".rdza").join("bin"));
        }
    }
    if let Some(prefix) = get("PREFIX") {
        let path = PathBuf::from(prefix);
        if path.is_absolute() {
            dirs.push(path.join("bin"));
        }
    }
    dirs
}

pub fn find_binary(shell: Option<&Shell>, binaries: &[&str]) -> Option<PathBuf> {
    let extra = search_dirs(shell);
    let path_var = shell
        .and_then(|s| s.get_var("PATH").map(|v| v.to_string()))
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(first) = extra.first() {
        if std::env::var_os("ZLOM_TOOLS_DIR").is_some()
            || shell.is_some_and(|s| s.get_var("ZLOM_TOOLS_DIR").is_some())
        {
            dirs.push(first.clone());
        }
    }
    dirs.extend(
        crate::os::split_path_list(&path_var)
            .into_iter()
            .filter(|entry| crate::os::path_entry_is_absolute(entry))
            .map(PathBuf::from),
    );
    dirs.extend(extra.into_iter().skip(1));
    for name in binaries {
        for dir in &dirs {
            if !dir.is_absolute() {
                continue;
            }
            for candidate_name in crate::os::exe_candidates(name) {
                let cand = dir.join(candidate_name);
                // Właściciel my/root i brak zapisu grupy/innych:
                // world-writable adb w PATH nie może się wykonać.
                if crate::secure_io::trusted_executable(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub detail: String,
}

/// `adb devices -l`: linie "SERIAL\tdevice usb:... product:...".
pub fn valid_device_serial(serial: &str) -> bool {
    !serial.is_empty()
        && serial.len() <= 128
        && !serial.starts_with('-')
        && serial
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

pub fn parse_adb_devices(text: &str) -> Vec<Device> {
    let mut out = Vec::new();
    for line in text.lines().take(1024) {
        let line = line.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let state = parts.next().unwrap_or("").to_string();
        if !matches!(
            state.as_str(),
            "device"
                | "unauthorized"
                | "offline"
                | "recovery"
                | "sideload"
                | "bootloader"
                | "host"
                | "no"
        ) {
            continue;
        }
        if !valid_device_serial(serial) {
            continue;
        }
        out.push(Device {
            serial: serial.to_string(),
            state,
            detail: parts
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(512)
                .collect(),
        });
    }
    out
}

/// `fastboot devices`: linie "SERIAL\tfastboot".
pub fn parse_fastboot_devices(text: &str) -> Vec<Device> {
    text.lines()
        .take(1024)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?;
            let state = parts.next().unwrap_or("fastboot");
            if state != "fastboot" || !valid_device_serial(serial) {
                return None;
            }
            Some(Device {
                serial: serial.to_string(),
                state: state.to_string(),
                detail: parts
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(512)
                    .collect(),
            })
        })
        .collect()
}

/// `lsusb`: "Bus 001 Device 004: ID 18d1:4ee7 Google Inc. Nexus".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbDevice {
    pub bus: String,
    pub device: String,
    pub vid_pid: String,
    pub name: String,
}

pub fn parse_lsusb(text: &str) -> Vec<UsbDevice> {
    let mut out = Vec::new();
    for line in text.lines().take(1024) {
        let line = line.trim();
        // Bus BBB Device DDD: ID vvvv:pppp nazwa
        let Some(rest) = line.strip_prefix("Bus ") else {
            continue;
        };
        let mut it = rest.splitn(2, " Device ");
        let (Some(bus), Some(rest)) = (it.next(), it.next()) else {
            continue;
        };
        let Some((device, rest)) = rest.split_once(": ID ") else {
            continue;
        };
        let (vid_pid, name) = match rest.split_once(' ') {
            Some((vp, n)) => (vp.to_string(), n.trim().to_string()),
            None => (rest.to_string(), String::new()),
        };
        out.push(UsbDevice {
            bus: bus.trim().chars().take(16).collect(),
            device: device.trim().chars().take(16).collect(),
            vid_pid: vid_pid.chars().take(16).collect(),
            name: name.chars().take(256).collect(),
        });
    }
    out
}

/// Znane VID:PID trybów flashowania / modemów (wykrywanie, nie bypass).
pub fn usb_mode_hint(vid_pid: &str) -> Option<&'static str> {
    match vid_pid.to_ascii_lowercase().as_str() {
        "18d1:4ee0" | "18d1:4ee7" | "18d1:d001" => Some("adb/fastboot (Google)"),
        "04e8:685d" => Some("Samsung download mode (heimdall)"),
        "04e8:6860" => Some("Samsung MTP/adb"),
        "0fce:0dde" | "0fce:0d6e" => Some("Sony flashmode/fastboot"),
        "05c6:9008" => Some("Qualcomm EDL 9008 (tylko wykrycie; bez firehose/bypass)"),
        "0e8d:0003" | "0e8d:2000" => Some("MediaTek preloader"),
        "12d1:14fe" | "12d1:1506" => Some("modem Huawei (usb_modeswitch)"),
        "19d2:2000" | "19d2:0016" => Some("modem ZTE (usb_modeswitch)"),
        _ => None,
    }
}

/// Partycje, które wolno flashować wrapperem. Poza listą = odmowa.
pub const FLASH_PARTITIONS: &[&str] = &[
    "boot",
    "init_boot",
    "recovery",
    "vendor_boot",
    "dtbo",
    "vbmeta",
    "vbmeta_system",
    "vbmeta_vendor",
    "system",
    "vendor",
    "product",
    "odm",
    "super",
    "userdata",
    "cache",
    "modem",
    "abl",
    "xbl",
    "tz",
    "hyp",
    "keymaster",
    "devcfg",
    "LOGO",
    "BOOT",
    "RECOVERY",
    "SYSTEM",
    "CACHE",
    "HIDDEN",
    "RADIO",
    "MODEM",
];

pub fn validate_partition(partition: &str) -> Result<(), String> {
    // Slot suffix _a/_b dozwolony dla partycji A/B.
    let base = partition
        .strip_suffix("_a")
        .or_else(|| partition.strip_suffix("_b"))
        .unwrap_or(partition);
    if FLASH_PARTITIONS.contains(&base) || FLASH_PARTITIONS.contains(&partition) {
        Ok(())
    } else {
        Err(format!(
            "partycja `{partition}` poza allowlistą flashowania ({}); \
             flashuj tylko własne urządzenie i znane partycje",
            FLASH_PARTITIONS.join(", ")
        ))
    }
}

/// Komendy odrzucane zawsze: odblokowywanie, FRP, kasowanie całych
/// partycji spoza wrappera, omijanie zabezpieczeń.
pub fn dangerous_reason(args: &[String]) -> Option<&'static str> {
    let joined = args.join(" ").to_ascii_lowercase();
    const BAD: &[(&str, &str)] = &[
        ("oem unlock", "odblokowywanie bootloadera"),
        ("flashing unlock", "odblokowywanie bootloadera"),
        ("flashing lock", "blokowanie bootloadera przez wrapper"),
        ("oem lock", "blokowanie bootloadera przez wrapper"),
        ("frp", "FRP / factory reset protection"),
        ("erase ", "kasowanie partycji (erase)"),
        ("format ", "formatowanie partycji"),
        ("-w", "wipe danych (-w)"),
        ("wipe", "wipe danych"),
        ("sideload", "sideload spoza wrappera"),
        ("disable-verity", "wyłączanie verity"),
        ("disable-verification", "wyłączanie weryfikacji"),
        ("set_active", "zmiana aktywnego slotu spoza wrappera"),
        ("delete-logical-partition", "kasowanie partycji logicznych"),
        ("create-logical-partition", "tworzenie partycji logicznych"),
        (
            "resize-logical-partition",
            "zmiana rozmiaru partycji logicznych",
        ),
        ("firehose", "Qualcomm firehose / EDL bypass"),
        ("edl", "tryb EDL / bypass"),
    ];
    for (needle, why) in BAD {
        if joined.contains(needle) {
            return Some(why);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    pub kind: &'static str,
}

pub fn image_kind(head: &[u8]) -> &'static str {
    if head.starts_with(b"ANDROID!") {
        "android boot image"
    } else if head.starts_with(&[0x7f, b'E', b'L', b'F']) {
        "ELF"
    } else if head.starts_with(b"PK\x03\x04") {
        "zip/apk"
    } else if head.starts_with(&[0x1f, 0x8b]) {
        "gzip"
    } else if head.len() >= 4 && &head[..4] == b"\xd7\xb7\xab\x1e" {
        "dtbo"
    } else if head.starts_with(b"AVB0") {
        "vbmeta (AVB)"
    } else {
        "raw/nieznany"
    }
}

pub fn inspect_image(path: &Path) -> Result<ImageInfo, String> {
    // Tylko plik regularny i hash strumieniowy: obraz super/system
    // może mieć GiB, a FIFO/urządzenie nie może zawiesić wrappera.
    let meta = std::fs::metadata(path).map_err(|e| format!("obraz {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "obraz {} nie jest plikiem regularnym",
            path.display()
        ));
    }
    if meta.len() == 0 {
        return Err(format!("obraz {} jest pusty", path.display()));
    }
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("obraz {}: {e}", path.display()))?;
    let mut hasher = crate::backup::Sha256::new();
    let mut head = Vec::new();
    let mut size: u64 = 0;
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut chunk)
            .map_err(|e| format!("obraz {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        if head.len() < 16 {
            head.extend_from_slice(&chunk[..n.min(16 - head.len())]);
        }
        hasher.update(&chunk[..n]);
        size = size.saturating_add(n as u64);
    }
    if size == 0 {
        return Err(format!("obraz {} jest pusty", path.display()));
    }
    Ok(ImageInfo {
        path: path.to_path_buf(),
        size,
        sha256: hasher.finalize_hex(),
        kind: image_kind(&head),
    })
}

/// Porty serial widoczne w /dev (Linux/Termux przez OTG: ttyUSB/ACM).
pub fn serial_ports() -> Vec<PathBuf> {
    serial_ports_in(Path::new("/dev"))
}

pub fn serial_ports_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.take(8192).flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("ttyUSB")
                || name.starts_with("ttyACM")
                || name.starts_with("ttyS")
                || name.starts_with("rfcomm")
            {
                out.push(entry.path());
            }
        }
    }
    out.sort();
    out
}

pub fn valid_baud(baud: &str) -> bool {
    matches!(
        baud,
        "9600"
            | "19200"
            | "38400"
            | "57600"
            | "115200"
            | "230400"
            | "460800"
            | "921600"
            | "1500000"
            | "2000000"
    )
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Opts {
    pub dry_run: bool,
    pub confirm: Option<String>,
    pub serial: Option<String>,
    pub rest: Vec<String>,
}

/// Wspólne opcje wrapperów: --dry-run, --confirm SERIAL,
/// -s/--serial SERIAL. Reszta bez zmian; po `--` literalnie.
pub fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut opts = Opts::default();
    let mut i = 0;
    let mut literal = false;
    while i < args.len() {
        let a = &args[i];
        if literal {
            opts.rest.push(a.clone());
            i += 1;
            continue;
        }
        match a.as_str() {
            "--" => literal = true,
            "--dry-run" => opts.dry_run = true,
            "--confirm" => {
                let v = args
                    .get(i + 1)
                    .ok_or("--confirm wymaga seriala urządzenia")?;
                if !valid_device_serial(v) {
                    return Err(format!("nieprawidłowy serial: {v}"));
                }
                opts.confirm = Some(v.clone());
                i += 1;
            }
            "-s" | "--serial" => {
                let v = args.get(i + 1).ok_or("-s/--serial wymaga seriala")?;
                if !valid_device_serial(v) {
                    return Err(format!("nieprawidłowy serial: {v}"));
                }
                opts.serial = Some(v.clone());
                i += 1;
            }
            _ => {
                if let Some(v) = a.strip_prefix("--confirm=") {
                    if !valid_device_serial(v) {
                        return Err(format!("nieprawidłowy serial: {v}"));
                    }
                    opts.confirm = Some(v.to_string());
                } else if let Some(v) = a.strip_prefix("--serial=") {
                    if !valid_device_serial(v) {
                        return Err(format!("nieprawidłowy serial: {v}"));
                    }
                    opts.serial = Some(v.to_string());
                } else {
                    opts.rest.push(a.clone());
                }
            }
        }
        i += 1;
    }
    Ok(opts)
}

fn run_inherit(shell: &Shell, program: &Path, args: &[String], err: &mut dyn Write) -> i32 {
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.env_clear();
    for (k, v) in shell.child_env() {
        cmd.env(k, v);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                crate::sys::reset_child_signals();
                Ok(())
            });
        }
    }
    match cmd.status() {
        Ok(status) => crate::exec::exit_status_code(&status),
        Err(e) => {
            let _ = writeln!(err, "zlom: {}: {e}", program.display());
            126
        }
    }
}

fn capture(shell: &Shell, program: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.env_clear();
    for (k, v) in shell.child_env() {
        cmd.env(k, v);
    }
    let out =
        crate::secure_io::run_captured(&mut cmd, std::time::Duration::from_secs(15), 1024 * 1024)
            .ok()?;
    if out.timed_out {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn missing(err: &mut dyn Write, tool_name: &str) -> i32 {
    if let Some(t) = tool(tool_name) {
        let _ = writeln!(
            err,
            "zlom: brak narzędzia `{}` (pakiet {}). Zainstaluj: {}",
            t.binaries.join(" / "),
            t.package,
            t.install
        );
    }
    127
}

fn print_cmd(out: &mut dyn Write, program: &Path, args: &[String]) {
    let program = crate::secure_io::sanitize_one_line(&program.to_string_lossy());
    let args: Vec<String> = args
        .iter()
        .map(|a| crate::secure_io::sanitize_one_line(a))
        .collect();
    let _ = writeln!(out, "+ {program} {}", args.join(" "));
}

/// Potwierdzenie flashowania: --confirm musi zgadzać się z serialem
/// urządzenia (albo, bez wykrytego seriala, być niepusty i równy
/// -s). Interaktywnie: wpisz serial. Dry-run nie wymaga.
pub fn check_confirmation(opts: &Opts, detected_serial: Option<&str>) -> Result<(), String> {
    if opts.dry_run {
        return Ok(());
    }
    let expected = detected_serial.or(opts.serial.as_deref());
    match (&opts.confirm, expected) {
        (Some(c), Some(e)) if c == e => Ok(()),
        (Some(_), Some(e)) => Err(format!(
            "potwierdzenie nie zgadza się z serialem urządzenia ({e}); \
             flashowanie wstrzymane"
        )),
        // Bez wykrytego/wskazanego seriala dowolne --confirm nie wiąże
        // operacji z urządzeniem: fastboot mógłby poczekać na inne.
        _ => Err("flashowanie wymaga wykrytego urządzenia i potwierdzenia \
             jego seriala: podłącz urządzenie, sprawdź `flash devices`, \
             dodaj --confirm <serial> albo najpierw --dry-run"
            .into()),
    }
}

fn confirm_interactive(
    opts: &Opts,
    detected: Option<&str>,
    err: &mut dyn Write,
) -> Result<(), String> {
    if check_confirmation(opts, detected).is_ok() {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return check_confirmation(opts, detected);
    }
    let Some(expected) = detected.or(opts.serial.as_deref()) else {
        return check_confirmation(opts, detected);
    };
    let _ = write!(
        err,
        "FLASH własnego urządzenia ({}): wpisz serial, aby potwierdzić: ",
        crate::secure_io::sanitize_one_line(expected)
    );
    let _ = err.flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .take(256)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let typed = line.trim();
    if typed == expected {
        Ok(())
    } else {
        Err("potwierdzenie nie zgadza się; flashowanie wstrzymane".into())
    }
}

pub const ANDROID_HELP: &str = "\
android — adb/fastboot (android-tools), heimdall, usb_modeswitch
  android tools                 wykryte narzędzia i jak zainstalować brakujące
  android devices               adb + fastboot + USB (lsusb, tryby flash)
  android install [-s SERIAL] PLIK.apk [--dry-run]
  android shell [-s SERIAL] [komenda...]
  android logcat [-s SERIAL] [opcje adb logcat]
  android reboot [-s SERIAL] [bootloader|recovery|system]
  android push|pull [-s SERIAL] ŹRÓDŁO CEL
  android usb                   urządzenia USB i podpowiedź trybu
  android switch [--dry-run] [opcje usb_modeswitch]
                                przełącz modem USB (domyślnie -v/-p z lsusb
                                podajesz sam; bez argumentów pokazuje lsusb)
flash — flashowanie własnego urządzenia, z potwierdzeniem
  flash devices                 fastboot + heimdall detect
  flash info [-s SERIAL]        fastboot getvar all (tylko odczyt)
  flash boot|recovery|PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]
  flash heimdall PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]
  flash heimdall pit            heimdall print-pit (tylko odczyt)
  Partycje tylko z allowlisty; unlock/FRP/erase/wipe odrzucane.
serial — terminal serial / PuTTY
  serial list                   porty /dev/ttyUSB*, ttyACM*, ttyS*
  serial open [PORT] [BAUD]     picocom/minicom/screen (domyślnie 115200)
  serial plink HOST [opcje]     plink SSH; serial plink --serial PORT [BAUD]
Instalacja narzędzi: rdza install android-tools heimdall usb-modeswitch putty picocom
  (indeks Termuxa RDZA; na desktopie apt/pkg odpowiedniki w `android tools`).";

fn cmd_tools(shell: &Shell, out: &mut dyn Write) -> i32 {
    for t in TOOLS {
        match find_binary(Some(shell), t.binaries) {
            Some(p) => {
                let _ = writeln!(out, "{:<16} {} — {}", t.name, p.display(), t.desc);
            }
            None => {
                let _ = writeln!(out, "{:<16} BRAK — {}", t.name, t.desc);
                let _ = writeln!(out, "{:<16}   zainstaluj: {}", "", t.install);
            }
        }
    }
    0
}

fn cmd_devices(shell: &Shell, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let mut any = false;
    if let Some(adb) = find_binary(Some(shell), tool("adb").unwrap().binaries) {
        any = true;
        let _ = writeln!(out, "adb ({}):", adb.display());
        match capture(shell, &adb, &["devices", "-l"]) {
            Some(text) => {
                let devs = parse_adb_devices(&text);
                if devs.is_empty() {
                    let _ = writeln!(out, "  (brak urządzeń; włącz debugowanie USB)");
                }
                for d in devs {
                    let _ = writeln!(
                        out,
                        "  {}  {}  {}",
                        crate::secure_io::sanitize_one_line(&d.serial),
                        crate::secure_io::sanitize_one_line(&d.state),
                        crate::secure_io::sanitize_one_line(&d.detail)
                    );
                }
            }
            None => {
                let _ = writeln!(err, "  adb devices nie odpowiada");
            }
        }
    }
    if let Some(fb) = find_binary(Some(shell), tool("fastboot").unwrap().binaries) {
        any = true;
        let _ = writeln!(out, "fastboot ({}):", fb.display());
        match capture(shell, &fb, &["devices"]) {
            Some(text) => {
                let devs = parse_fastboot_devices(&text);
                if devs.is_empty() {
                    let _ = writeln!(out, "  (brak urządzeń w trybie fastboot)");
                }
                for d in devs {
                    let _ = writeln!(
                        out,
                        "  {}  {}",
                        crate::secure_io::sanitize_one_line(&d.serial),
                        crate::secure_io::sanitize_one_line(&d.state)
                    );
                }
            }
            None => {
                let _ = writeln!(err, "  fastboot devices nie odpowiada");
            }
        }
    }
    if let Some(lsusb) = find_binary(Some(shell), &["lsusb"]) {
        if let Some(text) = capture(shell, &lsusb, &[]) {
            let devs = parse_lsusb(&text);
            if !devs.is_empty() {
                any = true;
                let _ = writeln!(out, "USB:");
                for d in devs {
                    let hint = usb_mode_hint(&d.vid_pid)
                        .map(|h| format!("  [{h}]"))
                        .unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "  {}:{} {} {}{}",
                        crate::secure_io::sanitize_one_line(&d.bus),
                        crate::secure_io::sanitize_one_line(&d.device),
                        crate::secure_io::sanitize_one_line(&d.vid_pid),
                        crate::secure_io::sanitize_one_line(&d.name),
                        hint
                    );
                }
            }
        }
    }
    if !any {
        let _ = writeln!(err, "brak adb/fastboot/lsusb; patrz: android tools");
        return 127;
    }
    0
}

fn adb_args(opts: &Opts, base: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    if let Some(s) = &opts.serial {
        v.push("-s".into());
        v.push(s.clone());
    }
    v.extend(base.iter().map(|s| s.to_string()));
    v.extend(opts.rest.iter().cloned());
    v
}

fn valid_positional_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.starts_with('-')
        && !path.chars().any(|c| c.is_control())
}

fn validate_logcat_args(args: &[String]) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-d" | "-c" => {}
            "-v" | "-b" | "-t" | "-T" | "-e" | "--pid" => {
                let value = args.get(i + 1).ok_or("logcat: opcja wymaga wartości")?;
                if value.starts_with('-') || value.chars().any(|c| c.is_control()) {
                    return Err("logcat: nieprawidłowa wartość opcji".to_string());
                }
                i += 1;
            }
            _ if arg.starts_with("--pid=") => {}
            _ if !arg.starts_with('-') && !arg.chars().any(|c| c.is_control()) => {}
            _ => {
                return Err(format!(
                    "logcat: opcja {arg} niedozwolona w wrapperze (bez zapisu do pliku)"
                ))
            }
        }
        i += 1;
    }
    Ok(())
}

/// usb_modeswitch: tylko przełączanie po VID/PID i tryby -J/-W/-R;
/// pliki konfiguracyjne (-c/-f/--config) są poza wrapperem.
pub fn validate_switch_args(args: &[String]) -> Result<(), String> {
    if let Some(why) = dangerous_reason(args) {
        return Err(why.to_string());
    }
    let mut i = 0;
    let mut has_vid_pid = false;
    while i < args.len() {
        match args[i].as_str() {
            "-v" | "-p" | "-V" | "-P" => {
                let value = args
                    .get(i + 1)
                    .ok_or("usb_modeswitch: opcja wymaga wartości")?;
                if value.len() != 4 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Err(format!(
                        "usb_modeswitch: VID/PID musi być 4 znakami hex: {value}"
                    ));
                }
                has_vid_pid = true;
                i += 1;
            }
            "-J" | "-W" | "-R" | "-s" | "-u" | "-d" => {}
            other => {
                return Err(format!(
                    "usb_modeswitch: argument {other} niedozwolony w wrapperze \
                     (dozwolone -v/-p/-V/-P VID/PID oraz -J/-W/-R)"
                ))
            }
        }
        i += 1;
    }
    if !has_vid_pid {
        return Err("usb_modeswitch: podaj -v VID -p PID".to_string());
    }
    Ok(())
}

pub fn valid_serial_port(port: &str) -> bool {
    if crate::os::is_windows() {
        let upper = port.to_ascii_uppercase();
        return upper.starts_with("COM")
            && upper.len() > 3
            && upper[3..].chars().all(|c| c.is_ascii_digit());
    }
    let path = Path::new(port);
    path.is_absolute()
        && port.len() <= 256
        && !port.chars().any(|c| c.is_control())
        && path
            .file_name()
            .map(|name| {
                let name = name.to_string_lossy();
                name.starts_with("ttyUSB")
                    || name.starts_with("ttyACM")
                    || name.starts_with("ttyS")
                    || name.starts_with("rfcomm")
                    || name.starts_with("tty.")
                    || name.starts_with("cu.")
            })
            .unwrap_or(false)
}

pub fn cmd_android(
    shell: &mut Shell,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(out, "{ANDROID_HELP}");
        return 0;
    };
    match sub {
        "-h" | "--help" | "help" => {
            let _ = writeln!(out, "{ANDROID_HELP}");
            0
        }
        "tools" => cmd_tools(shell, out),
        "devices" | "usb" => cmd_devices(shell, out, err),
        "install" | "shell" | "logcat" | "reboot" | "push" | "pull" => {
            let opts = match parse_opts(&args[1..]) {
                Ok(o) => o,
                Err(e) => {
                    let _ = writeln!(err, "android {sub}: {e}");
                    return 2;
                }
            };
            if let Some(why) = dangerous_reason(&opts.rest) {
                let _ = writeln!(err, "android {sub}: odrzucone ({why})");
                return 2;
            }
            let mut opts = opts;
            match sub {
                "install" => {
                    if opts.rest.len() != 1 {
                        let _ = writeln!(err, "android install: podaj dokładnie jeden plik .apk");
                        return 2;
                    }
                    match std::fs::canonicalize(&opts.rest[0]) {
                        Ok(apk) if apk.is_file() => {
                            opts.rest[0] = apk.to_string_lossy().into_owned();
                        }
                        _ => {
                            let _ = writeln!(err, "android install: podaj istniejący plik .apk");
                            return 2;
                        }
                    }
                }
                "reboot" => {
                    if opts.rest.len() > 1
                        || opts.rest.first().is_some_and(|mode| {
                            !matches!(
                                mode.as_str(),
                                "bootloader" | "recovery" | "system" | "fastboot"
                            )
                        })
                    {
                        let _ = writeln!(err, "android reboot: tryb bootloader|recovery|system");
                        return 2;
                    }
                }
                "push" | "pull" => {
                    if opts.rest.len() != 2
                        || opts.rest.iter().any(|path| !valid_positional_path(path))
                    {
                        let _ = writeln!(
                            err,
                            "android {sub}: użycie: android {sub} ŹRÓDŁO CEL (bez opcji)"
                        );
                        return 2;
                    }
                }
                "logcat" => {
                    if let Err(e) = validate_logcat_args(&opts.rest) {
                        let _ = writeln!(err, "android {e}");
                        return 2;
                    }
                }
                _ => {}
            }
            let Some(adb) = find_binary(Some(shell), tool("adb").unwrap().binaries) else {
                return missing(err, "adb");
            };
            let base: &[&str] = match sub {
                "install" => &["install", "-r"],
                "shell" => &["shell"],
                "logcat" => &["logcat"],
                "reboot" => &["reboot"],
                "push" => &["push"],
                _ => &["pull"],
            };
            let full = adb_args(&opts, base);
            print_cmd(out, &adb, &full);
            if opts.dry_run {
                return 0;
            }
            run_inherit(shell, &adb, &full, err)
        }
        "switch" => {
            let opts = match parse_opts(&args[1..]) {
                Ok(o) => o,
                Err(e) => {
                    let _ = writeln!(err, "android switch: {e}");
                    return 2;
                }
            };
            if !opts.rest.is_empty() {
                if let Err(e) = validate_switch_args(&opts.rest) {
                    let _ = writeln!(err, "android switch: {e}");
                    return 2;
                }
            }
            if opts.rest.is_empty() {
                let _ = writeln!(
                    out,
                    "usb_modeswitch: podaj -v VID -p PID (z `android usb`), \
                     np. android switch -v 12d1 -p 14fe -J"
                );
                return cmd_devices(shell, out, err);
            }
            let Some(bin) = find_binary(Some(shell), tool("usb_modeswitch").unwrap().binaries)
            else {
                if opts.dry_run {
                    let _ = writeln!(
                        out,
                        "+ usb_modeswitch {} (dry-run, brak narzędzia)",
                        opts.rest
                            .iter()
                            .map(|a| crate::secure_io::sanitize_one_line(a))
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                    return 0;
                }
                return missing(err, "usb_modeswitch");
            };
            print_cmd(out, &bin, &opts.rest);
            if opts.dry_run {
                return 0;
            }
            run_inherit(shell, &bin, &opts.rest, err)
        }
        other => {
            let _ = writeln!(err, "android: nieznana komenda `{other}`\n{ANDROID_HELP}");
            2
        }
    }
}

fn fastboot_serials(shell: &Shell) -> Vec<String> {
    let Some(fb) = find_binary(Some(shell), tool("fastboot").unwrap().binaries) else {
        return Vec::new();
    };
    let Some(text) = capture(shell, &fb, &["devices"]) else {
        return Vec::new();
    };
    parse_fastboot_devices(&text)
        .into_iter()
        .map(|d| d.serial)
        .collect()
}

pub fn cmd_flash(
    shell: &mut Shell,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(out, "{ANDROID_HELP}");
        return 0;
    };
    match sub {
        "-h" | "--help" | "help" => {
            let _ = writeln!(out, "{ANDROID_HELP}");
            0
        }
        "devices" => {
            let mut code = cmd_devices(shell, out, err);
            if let Some(h) = find_binary(Some(shell), tool("heimdall").unwrap().binaries) {
                let _ = writeln!(out, "heimdall ({}):", h.display());
                let c = run_inherit(shell, &h, &["detect".into()], err);
                if code == 127 {
                    code = c;
                }
            }
            code
        }
        "info" => {
            let opts = match parse_opts(&args[1..]) {
                Ok(o) => o,
                Err(e) => {
                    let _ = writeln!(err, "flash info: {e}");
                    return 2;
                }
            };
            if !opts.rest.is_empty() {
                let _ = writeln!(err, "flash info: bez dodatkowych argumentów");
                return 2;
            }
            let Some(fb) = find_binary(Some(shell), tool("fastboot").unwrap().binaries) else {
                return missing(err, "fastboot");
            };
            let mut full: Vec<String> = Vec::new();
            if let Some(s) = &opts.serial {
                full.push("-s".into());
                full.push(s.clone());
            }
            full.extend(["getvar".into(), "all".into()]);
            print_cmd(out, &fb, &full);
            if opts.dry_run {
                return 0;
            }
            run_inherit(shell, &fb, &full, err)
        }
        "heimdall" => {
            let rest = &args[1..];
            if rest.first().map(String::as_str) == Some("pit") {
                let opts = match parse_opts(&rest[1..]) {
                    Ok(o) => o,
                    Err(e) => {
                        let _ = writeln!(err, "flash heimdall pit: {e}");
                        return 2;
                    }
                };
                if !opts.rest.is_empty() {
                    let _ = writeln!(err, "flash heimdall pit: bez dodatkowych argumentów");
                    return 2;
                }
                let Some(h) = find_binary(Some(shell), tool("heimdall").unwrap().binaries) else {
                    return missing(err, "heimdall");
                };
                print_cmd(out, &h, &["print-pit".into()]);
                if opts.dry_run {
                    return 0;
                }
                return run_inherit(shell, &h, &["print-pit".into()], err);
            }
            flash_image(shell, rest, true, out, err)
        }
        _ => flash_image(shell, args, false, out, err),
    }
}

fn flash_image(
    shell: &mut Shell,
    args: &[String],
    heimdall: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let opts = match parse_opts(args) {
        Ok(o) => o,
        Err(e) => {
            let _ = writeln!(err, "flash: {e}");
            return 2;
        }
    };
    if let Some(why) = dangerous_reason(&opts.rest) {
        let _ = writeln!(err, "flash: odrzucone ({why}); bez bypassów blokad");
        return 2;
    }
    if opts.rest.len() > 2 {
        let _ = writeln!(err, "flash: za dużo argumentów (PARTYCJA OBRAZ)");
        return 2;
    }
    let (Some(partition), Some(image)) = (opts.rest.first(), opts.rest.get(1)) else {
        let _ = writeln!(
            err,
            "flash: użycie: flash {}PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]",
            if heimdall { "heimdall " } else { "" }
        );
        return 2;
    };
    if let Err(e) = validate_partition(partition) {
        let _ = writeln!(err, "flash: {e}");
        return 2;
    }
    // Kanoniczna ścieżka bezwzględna: obraz o nazwie `-coś.img`
    // nie stanie się opcją fastboot/heimdall.
    let image_path = match std::fs::canonicalize(image) {
        Ok(path) => path,
        Err(e) => {
            let _ = writeln!(err, "flash: obraz {image}: {e}");
            return 2;
        }
    };
    let image = &image_path.to_string_lossy().into_owned();
    let info = match inspect_image(&image_path) {
        Ok(i) => i,
        Err(e) => {
            let _ = writeln!(err, "flash: {e}");
            return 2;
        }
    };
    let _ = writeln!(
        out,
        "obraz: {} ({} B, {}, sha256:{})",
        crate::secure_io::sanitize_one_line(&info.path.to_string_lossy()),
        info.size,
        info.kind,
        info.sha256
    );
    let tool_name = if heimdall { "heimdall" } else { "fastboot" };
    let Some(bin) = find_binary(Some(shell), tool(tool_name).unwrap().binaries) else {
        if opts.dry_run {
            let _ = writeln!(
                out,
                "+ {tool_name} flash {partition} {} (dry-run, brak narzędzia)",
                crate::secure_io::sanitize_one_line(image)
            );
            return 0;
        }
        return missing(err, tool_name);
    };
    // Wiązanie z urządzeniem: fastboot musi widzieć dokładnie to
    // urządzenie, które potwierdza użytkownik, i zawsze dostaje -s.
    // Heimdall nie raportuje seriala w tym wrapperze: wymagamy jawnego
    // -s + --confirm o tej samej wartości (deklaracja użytkownika;
    // fizycznie heimdall rozmawia z jedynym urządzeniem w download mode).
    let effective_serial: Option<String> = if opts.dry_run {
        opts.serial.clone()
    } else if heimdall {
        match &opts.serial {
            Some(serial) => Some(serial.clone()),
            None => {
                let _ = writeln!(
                    err,
                    "flash heimdall: podaj -s <serial> i --confirm <serial> \
                     (heimdall nie raportuje seriala; potwierdzenie wiąże \
                     operację z deklarowanym urządzeniem)"
                );
                return 2;
            }
        }
    } else {
        let detected = fastboot_serials(shell);
        match &opts.serial {
            Some(serial) if detected.iter().any(|d| d == serial) => Some(serial.clone()),
            Some(serial) => {
                let _ = writeln!(
                    err,
                    "flash: urządzenie {serial} nie jest widoczne w fastboot \
                     (wykryte: {}); nic nie flashuję",
                    if detected.is_empty() {
                        "brak".to_string()
                    } else {
                        detected.join(", ")
                    }
                );
                return 2;
            }
            None if detected.len() == 1 => Some(detected[0].clone()),
            None => {
                let _ = writeln!(
                    err,
                    "flash: wykryto {} urządzeń fastboot; podaj -s <serial> \
                     i --confirm <serial> (flash devices)",
                    detected.len()
                );
                return 2;
            }
        }
    };
    let full: Vec<String> = if heimdall {
        vec!["flash".into(), format!("--{partition}"), image.clone()]
    } else {
        let mut v: Vec<String> = Vec::new();
        if let Some(serial) = &effective_serial {
            v.push("-s".into());
            v.push(serial.clone());
        }
        v.extend(["flash".into(), partition.clone(), image.clone()]);
        v
    };
    print_cmd(out, &bin, &full);
    if opts.dry_run {
        let _ = writeln!(out, "dry-run: nic nie flashuję");
        return 0;
    }
    if let Err(e) = confirm_interactive(&opts, effective_serial.as_deref(), err) {
        let _ = writeln!(err, "flash: {e}");
        return 2;
    }
    run_inherit(shell, &bin, &full, err)
}

pub fn cmd_serial(
    shell: &mut Shell,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(sub) = args.first().map(String::as_str) else {
        let _ = writeln!(out, "{ANDROID_HELP}");
        return 0;
    };
    match sub {
        "-h" | "--help" | "help" => {
            let _ = writeln!(out, "{ANDROID_HELP}");
            0
        }
        "list" => {
            let ports = serial_ports();
            if ports.is_empty() {
                let _ = writeln!(
                    out,
                    "(brak portów serial w /dev; podłącz adapter USB-serial przez OTG)"
                );
            }
            for p in ports {
                let _ = writeln!(out, "{}", p.display());
            }
            0
        }
        "open" => {
            let opts = match parse_opts(&args[1..]) {
                Ok(o) => o,
                Err(e) => {
                    let _ = writeln!(err, "serial open: {e}");
                    return 2;
                }
            };
            let port = match opts.rest.first() {
                Some(p) => p.clone(),
                None => match serial_ports().into_iter().next() {
                    Some(p) => p.to_string_lossy().into_owned(),
                    None => {
                        let _ = writeln!(err, "serial open: brak portu; patrz serial list");
                        return 2;
                    }
                },
            };
            if opts.rest.len() > 2 || !valid_serial_port(&port) {
                let _ = writeln!(
                    err,
                    "serial open: port musi być /dev/ttyUSB*|ttyACM*|ttyS*|rfcomm* (serial list)"
                );
                return 2;
            }
            let baud = opts.rest.get(1).map(String::as_str).unwrap_or("115200");
            if !valid_baud(baud) {
                let _ = writeln!(err, "serial open: nieprawidłowy baud `{baud}`");
                return 2;
            }
            // picocom > minicom > screen; składnia per narzędzie.
            for (bin_name, argv) in [
                ("picocom", vec!["-b".into(), baud.into(), port.clone()]),
                (
                    "minicom",
                    vec!["-b".into(), baud.into(), "-D".into(), port.clone()],
                ),
                ("screen", vec![port.clone(), baud.into()]),
            ] {
                if let Some(bin) = find_binary(Some(shell), &[bin_name]) {
                    print_cmd(out, &bin, &argv);
                    if opts.dry_run {
                        return 0;
                    }
                    return run_inherit(shell, &bin, &argv, err);
                }
            }
            missing(err, "picocom")
        }
        "plink" | "putty" => {
            // --serial to opcja plinka, nie wrappera: tylko --dry-run
            // zdejmujemy sami, reszta literalnie.
            let mut opts = Opts::default();
            for a in &args[1..] {
                if a == "--dry-run" {
                    opts.dry_run = true;
                } else {
                    opts.rest.push(a.clone());
                }
            }
            if opts.rest.is_empty() {
                let _ = writeln!(
                    err,
                    "serial plink: użycie: serial plink HOST [opcje] | \
                     serial plink --serial PORT [BAUD]"
                );
                return 2;
            }
            let mut argv: Vec<String> = Vec::new();
            if opts.rest.first().map(String::as_str) == Some("--serial") {
                let Some(port) = opts.rest.get(1) else {
                    let _ = writeln!(err, "serial plink --serial: podaj port");
                    return 2;
                };
                if opts.rest.len() > 3 || !valid_serial_port(port) {
                    let _ = writeln!(err, "serial plink --serial: nieprawidłowy port");
                    return 2;
                }
                let baud = opts.rest.get(2).map(String::as_str).unwrap_or("115200");
                if !valid_baud(baud) {
                    let _ = writeln!(err, "serial plink: nieprawidłowy baud `{baud}`");
                    return 2;
                }
                argv.extend([
                    "-serial".into(),
                    port.clone(),
                    "-sercfg".into(),
                    format!("{baud},8,n,1,N"),
                ]);
            } else {
                // Host nie może być opcją plinka (-load/-pw/...).
                let host = &opts.rest[0];
                let host_ok = !host.starts_with('-')
                    && host.len() <= 255
                    && host.chars().all(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@' | ':')
                    });
                if !host_ok {
                    let _ = writeln!(err, "serial plink: nieprawidłowy host: {host}");
                    return 2;
                }
                argv.extend(opts.rest.iter().cloned());
            }
            let Some(bin) = find_binary(Some(shell), tool("plink").unwrap().binaries) else {
                if opts.dry_run {
                    let _ = writeln!(
                        out,
                        "+ plink {} (dry-run, brak narzędzia)",
                        argv.iter()
                            .map(|a| crate::secure_io::sanitize_one_line(a))
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                    return 0;
                }
                return missing(err, "plink");
            };
            print_cmd(out, &bin, &argv);
            if opts.dry_run {
                return 0;
            }
            run_inherit(shell, &bin, &argv, err)
        }
        other => {
            let _ = writeln!(err, "serial: nieznana komenda `{other}`\n{ANDROID_HELP}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_adb_and_fastboot() {
        let adb = parse_adb_devices(
            "List of devices attached\nABC123\tdevice usb:1-2 product:panther model:Pixel\nXYZ\tunauthorized\n* daemon started\n",
        );
        assert_eq!(adb.len(), 2);
        assert_eq!(adb[0].serial, "ABC123");
        assert_eq!(adb[0].state, "device");
        assert!(adb[0].detail.contains("Pixel"));
        let fb = parse_fastboot_devices("ABC123\tfastboot\n");
        assert_eq!(fb[0].serial, "ABC123");
    }

    #[test]
    fn parse_lsusb_and_hints() {
        let devs = parse_lsusb(
            "Bus 001 Device 004: ID 04e8:685d Samsung Electronics Co., Ltd\n\
             Bus 002 Device 001: ID 1d6b:0003 Linux Foundation\n",
        );
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].vid_pid, "04e8:685d");
        assert!(usb_mode_hint("04e8:685d").unwrap().contains("heimdall"));
        assert!(usb_mode_hint("05c6:9008").unwrap().contains("bez"));
        assert!(usb_mode_hint("1d6b:0003").is_none());
    }

    #[test]
    fn partition_allowlist() {
        assert!(validate_partition("boot").is_ok());
        assert!(validate_partition("boot_a").is_ok());
        assert!(validate_partition("BOOT").is_ok());
        assert!(validate_partition("frp").is_err());
        assert!(validate_partition("persist").is_err());
        assert!(validate_partition("../../etc").is_err());
    }

    #[test]
    fn dangerous_rejected() {
        assert!(dangerous_reason(&args(&["oem", "unlock"])).is_some());
        assert!(dangerous_reason(&args(&["flashing", "unlock"])).is_some());
        assert!(dangerous_reason(&args(&["erase", "userdata"])).is_some());
        assert!(dangerous_reason(&args(&["flash", "boot", "boot.img"])).is_none());
    }

    #[test]
    fn confirmation_rules() {
        let mut o = parse_opts(&args(&["boot", "boot.img", "--confirm", "ABC"])).unwrap();
        assert!(check_confirmation(&o, Some("ABC")).is_ok());
        assert!(check_confirmation(&o, Some("XYZ")).is_err());
        o.confirm = None;
        assert!(check_confirmation(&o, Some("ABC")).is_err());
        o.dry_run = true;
        assert!(check_confirmation(&o, Some("ABC")).is_ok());
    }

    #[test]
    fn image_inspect_and_kind() {
        assert_eq!(image_kind(b"ANDROID!rest"), "android boot image");
        assert_eq!(image_kind(b"AVB0rest"), "vbmeta (AVB)");
        let dir = std::env::temp_dir().join(format!("zlom-android-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("boot.img");
        std::fs::write(&img, b"ANDROID!hello").unwrap();
        let info = inspect_image(&img).unwrap();
        assert_eq!(info.size, 13);
        assert_eq!(info.sha256.len(), 64);
        assert!(inspect_image(&dir.join("brak.img")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opts_and_baud_and_ports() {
        let o = parse_opts(&args(&["-s", "ABC", "--dry-run", "install", "--", "-r"])).unwrap();
        assert_eq!(o.serial.as_deref(), Some("ABC"));
        assert!(o.dry_run);
        assert_eq!(o.rest, args(&["install", "-r"]));
        assert!(valid_baud("115200"));
        assert!(!valid_baud("12345"));
        let dir = std::env::temp_dir().join(format!("zlom-serial-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ttyUSB0"), b"").unwrap();
        std::fs::write(dir.join("ttyACM0"), b"").unwrap();
        std::fs::write(dir.join("null"), b"").unwrap();
        assert_eq!(serial_ports_in(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tools_registry_complete() {
        for name in [
            "adb",
            "fastboot",
            "heimdall",
            "usb_modeswitch",
            "plink",
            "picocom",
        ] {
            let t = tool(name).unwrap();
            assert!(!t.binaries.is_empty());
            assert!(t.install.contains("rdza install"));
        }
    }

    #[test]
    fn confirmation_requires_bound_serial() {
        let o = parse_opts(&args(&["boot", "boot.img", "--confirm", "ABC"])).unwrap();
        // Dowolne --confirm bez wykrytego/wskazanego urządzenia nie wystarcza.
        assert!(check_confirmation(&o, None).is_err());
        assert!(check_confirmation(&o, Some("ABC")).is_ok());
        let o = parse_opts(&args(&[
            "boot",
            "boot.img",
            "-s",
            "ABC",
            "--confirm",
            "ABC",
        ]))
        .unwrap();
        assert!(check_confirmation(&o, None).is_ok());
    }

    #[test]
    fn switch_and_serial_port_validation() {
        assert!(validate_switch_args(&args(&["-v", "12d1", "-p", "14fe", "-J"])).is_ok());
        assert!(validate_switch_args(&args(&["-c", "/tmp/evil.conf"])).is_err());
        assert!(validate_switch_args(&args(&["-v", "12d1", "--config", "x"])).is_err());
        assert!(validate_switch_args(&args(&["-v", "zzzz"])).is_err());
        assert!(valid_serial_port("/dev/ttyUSB0"));
        assert!(!valid_serial_port("-b"));
        assert!(!valid_serial_port("/etc/passwd"));
        assert!(!valid_serial_port("ttyUSB0"));
    }
}
