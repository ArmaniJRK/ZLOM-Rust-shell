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
use std::io::{BufRead, IsTerminal, Write};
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
    if let Some(d) = get("ZLOM_TOOLS_DIR") {
        dirs.push(PathBuf::from(d));
    }
    if let Some(home) = get("HOME") {
        dirs.push(PathBuf::from(home).join(".rdza").join("bin"));
    }
    if let Some(prefix) = get("PREFIX") {
        dirs.push(PathBuf::from(prefix).join("bin"));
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
    dirs.extend(std::env::split_paths(&path_var));
    dirs.extend(extra.into_iter().skip(1));
    for name in binaries {
        for dir in &dirs {
            let cand = dir.join(name);
            if is_executable(&cand) {
                return Some(cand);
            }
        }
    }
    None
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub detail: String,
}

/// `adb devices -l`: linie "SERIAL\tdevice usb:... product:...".
pub fn parse_adb_devices(text: &str) -> Vec<Device> {
    let mut out = Vec::new();
    for line in text.lines() {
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
        out.push(Device {
            serial: serial.to_string(),
            state,
            detail: parts.collect::<Vec<_>>().join(" "),
        });
    }
    out
}

/// `fastboot devices`: linie "SERIAL\tfastboot".
pub fn parse_fastboot_devices(text: &str) -> Vec<Device> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?;
            let state = parts.next().unwrap_or("fastboot");
            if state != "fastboot" {
                return None;
            }
            Some(Device {
                serial: serial.to_string(),
                state: state.to_string(),
                detail: parts.collect::<Vec<_>>().join(" "),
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
    for line in text.lines() {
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
            bus: bus.trim().to_string(),
            device: device.trim().to_string(),
            vid_pid,
            name,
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
    let data = std::fs::read(path).map_err(|e| format!("obraz {}: {e}", path.display()))?;
    if data.is_empty() {
        return Err(format!("obraz {} jest pusty", path.display()));
    }
    Ok(ImageInfo {
        path: path.to_path_buf(),
        size: data.len() as u64,
        sha256: crate::backup::sha256_hex(&data),
        kind: image_kind(&data[..data.len().min(16)]),
    })
}

/// Porty serial widoczne w /dev (Linux/Termux przez OTG: ttyUSB/ACM).
pub fn serial_ports() -> Vec<PathBuf> {
    serial_ports_in(Path::new("/dev"))
}

pub fn serial_ports_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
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
                opts.confirm = Some(v.clone());
                i += 1;
            }
            "-s" | "--serial" => {
                let v = args.get(i + 1).ok_or("-s/--serial wymaga seriala")?;
                opts.serial = Some(v.clone());
                i += 1;
            }
            _ => {
                if let Some(v) = a.strip_prefix("--confirm=") {
                    opts.confirm = Some(v.to_string());
                } else if let Some(v) = a.strip_prefix("--serial=") {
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
    let out = cmd.output().ok()?;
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
    let _ = writeln!(out, "+ {} {}", program.display(), args.join(" "));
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
        (Some(c), None) if !c.is_empty() => Ok(()),
        (Some(_), Some(e)) => Err(format!(
            "potwierdzenie nie zgadza się z serialem urządzenia ({e}); \
             flashowanie wstrzymane"
        )),
        _ => Err("flashowanie wymaga potwierdzenia własnego urządzenia: \
             dodaj --confirm <serial> (serial z `flash devices`) \
             albo najpierw --dry-run"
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
    let expected = detected.or(opts.serial.as_deref()).unwrap_or("");
    let _ = write!(
        err,
        "FLASH własnego urządzenia{}: wpisz serial, aby potwierdzić: ",
        if expected.is_empty() {
            String::new()
        } else {
            format!(" ({expected})")
        }
    );
    let _ = err.flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let typed = line.trim();
    if !typed.is_empty() && (expected.is_empty() || typed == expected) {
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
                    let _ = writeln!(out, "  {}  {}  {}", d.serial, d.state, d.detail);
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
                    let _ = writeln!(out, "  {}  {}", d.serial, d.state);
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
                        d.bus, d.device, d.vid_pid, d.name, hint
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
            if sub == "install" {
                match opts.rest.first() {
                    Some(apk) if Path::new(apk).is_file() => {}
                    _ => {
                        let _ = writeln!(err, "android install: podaj istniejący plik .apk");
                        return 2;
                    }
                }
            }
            if sub == "reboot" {
                if let Some(mode) = opts.rest.first() {
                    if !matches!(
                        mode.as_str(),
                        "bootloader" | "recovery" | "system" | "fastboot"
                    ) {
                        let _ = writeln!(err, "android reboot: tryb bootloader|recovery|system");
                        return 2;
                    }
                }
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
                        opts.rest.join(" ")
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

fn fastboot_serial(shell: &Shell) -> Option<String> {
    let fb = find_binary(Some(shell), tool("fastboot").unwrap().binaries)?;
    let text = capture(shell, &fb, &["devices"])?;
    parse_fastboot_devices(&text)
        .into_iter()
        .next()
        .map(|d| d.serial)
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
                let Some(h) = find_binary(Some(shell), tool("heimdall").unwrap().binaries) else {
                    return missing(err, "heimdall");
                };
                print_cmd(out, &h, &["print-pit".into()]);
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
    let info = match inspect_image(Path::new(image)) {
        Ok(i) => i,
        Err(e) => {
            let _ = writeln!(err, "flash: {e}");
            return 2;
        }
    };
    let _ = writeln!(
        out,
        "obraz: {} ({} B, {}, sha256:{})",
        info.path.display(),
        info.size,
        info.kind,
        info.sha256
    );
    let (tool_name, full): (&str, Vec<String>) = if heimdall {
        (
            "heimdall",
            vec!["flash".into(), format!("--{partition}"), image.clone()],
        )
    } else {
        let mut v: Vec<String> = Vec::new();
        if let Some(s) = &opts.serial {
            v.push("-s".into());
            v.push(s.clone());
        }
        v.extend(["flash".into(), partition.clone(), image.clone()]);
        ("fastboot", v)
    };
    let Some(bin) = find_binary(Some(shell), tool(tool_name).unwrap().binaries) else {
        if opts.dry_run {
            let _ = writeln!(
                out,
                "+ {tool_name} {} (dry-run, brak narzędzia)",
                full.join(" ")
            );
            return 0;
        }
        return missing(err, tool_name);
    };
    print_cmd(out, &bin, &full);
    if opts.dry_run {
        let _ = writeln!(out, "dry-run: nic nie flashuję");
        return 0;
    }
    let detected = if heimdall {
        opts.serial.clone()
    } else {
        fastboot_serial(shell)
    };
    if let Err(e) = confirm_interactive(&opts, detected.as_deref(), err) {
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
                argv.extend(opts.rest.iter().cloned());
            }
            let Some(bin) = find_binary(Some(shell), tool("plink").unwrap().binaries) else {
                if opts.dry_run {
                    let _ = writeln!(out, "+ plink {} (dry-run, brak narzędzia)", argv.join(" "));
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
}
