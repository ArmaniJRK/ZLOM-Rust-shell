//! Android-tools w COLA: `cola apk install|run` przez adb,
//! `cola flash` fastboot/heimdall z potwierdzeniem, `cola serial`
//! putty/plink/picocom, `cola usb` usb_modeswitch.
//!
//! Bezpieczeństwo jak w ZLOM (`android`/`flash`/`serial`):
//! flashowanie tylko własnego urządzenia, `--confirm <serial>`
//! albo wpisanie seriala interaktywnie, `--dry-run` pokazuje
//! komendę i SHA-256 obrazu, partycje z allowlisty, komendy
//! unlock/FRP/erase/wipe/firehose odrzucane (bez bypassów blokad).
//!
//! Narzędzia instaluje RDZA (`rdza install android-tools heimdall
//! usb-modeswitch putty picocom`, indeks Termuxa) albo pkg/apt;
//! COLA szuka ich w `$COLA_TOOLS_DIR`, PATH, `~/.rdza/bin`,
//! `$PREFIX/bin`.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    pub name: &'static str,
    pub binaries: &'static [&'static str],
    pub package: &'static str,
    pub install: &'static str,
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "adb",
        binaries: &["adb", "termux-adb"],
        package: "android-tools",
        install: "rdza install android-tools (albo pkg install android-tools)",
    },
    Tool {
        name: "fastboot",
        binaries: &["fastboot", "termux-fastboot"],
        package: "android-tools",
        install: "rdza install android-tools (albo pkg install android-tools)",
    },
    Tool {
        name: "heimdall",
        binaries: &["heimdall"],
        package: "heimdall",
        install: "rdza install heimdall (albo apt install heimdall-flash)",
    },
    Tool {
        name: "usb_modeswitch",
        binaries: &["usb_modeswitch"],
        package: "usb-modeswitch",
        install: "rdza install usb-modeswitch (albo apt install usb-modeswitch)",
    },
    Tool {
        name: "plink",
        binaries: &["plink", "putty"],
        package: "putty",
        install: "rdza install putty (albo apt install putty-tools)",
    },
    Tool {
        name: "picocom",
        binaries: &["picocom", "minicom", "screen"],
        package: "picocom",
        install: "rdza install picocom (albo pkg install picocom)",
    },
];

pub fn tool(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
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

pub fn find_binary(binaries: &[&str]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("COLA_TOOLS_DIR") {
        dirs.push(PathBuf::from(d));
    }
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    if let Some(home) = crate::home_dir() {
        dirs.push(home.join(".rdza").join("bin"));
    }
    if let Some(prefix) = std::env::var_os("PREFIX") {
        dirs.push(PathBuf::from(prefix).join("bin"));
    }
    for name in binaries {
        for dir in &dirs {
            // Windows: narzędzia Android SDK to adb.exe/fastboot.exe;
            // bez rozszerzenia PATH ich nie znajdzie.
            let mut names = vec![name.to_string()];
            if cfg!(windows) && !name.contains('.') {
                for ext in ["exe", "bat", "cmd"] {
                    names.push(format!("{name}.{ext}"));
                }
            }
            for cand_name in names {
                let cand = dir.join(cand_name);
                if is_executable(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    None
}

pub fn missing(tool_name: &str) -> String {
    match tool(tool_name) {
        Some(t) => format!(
            "cola: brak narzędzia `{}` (pakiet {}). Zainstaluj: {}",
            t.binaries.join(" / "),
            t.package,
            t.install
        ),
        None => format!("cola: brak narzędzia {tool_name}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub detail: String,
}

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
    let base = partition
        .strip_suffix("_a")
        .or_else(|| partition.strip_suffix("_b"))
        .unwrap_or(partition);
    if FLASH_PARTITIONS.contains(&base) || FLASH_PARTITIONS.contains(&partition) {
        Ok(())
    } else {
        Err(format!(
            "cola flash: partycja `{partition}` poza allowlistą ({})",
            FLASH_PARTITIONS.join(", ")
        ))
    }
}

pub fn dangerous_reason(args: &[String]) -> Option<&'static str> {
    let joined = args.join(" ").to_ascii_lowercase();
    const BAD: &[(&str, &str)] = &[
        ("oem unlock", "odblokowywanie bootloadera"),
        ("flashing unlock", "odblokowywanie bootloadera"),
        ("flashing lock", "blokowanie bootloadera przez wrapper"),
        ("oem lock", "blokowanie bootloadera przez wrapper"),
        ("frp", "FRP"),
        ("erase ", "kasowanie partycji (erase)"),
        ("format ", "formatowanie partycji"),
        ("wipe", "wipe danych"),
        ("disable-verity", "wyłączanie verity"),
        ("disable-verification", "wyłączanie weryfikacji"),
        ("set_active", "zmiana aktywnego slotu spoza wrappera"),
        ("delete-logical-partition", "kasowanie partycji logicznych"),
        ("create-logical-partition", "tworzenie partycji logicznych"),
        ("firehose", "Qualcomm firehose / EDL bypass"),
        ("edl", "tryb EDL / bypass"),
    ];
    BAD.iter()
        .find(|(needle, _)| joined.contains(needle))
        .map(|(_, why)| *why)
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
    } else if head.starts_with(b"AVB0") {
        "vbmeta (AVB)"
    } else {
        "raw/nieznany"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    pub size: u64,
    pub sha256: String,
    pub kind: &'static str,
}

pub fn inspect_image(path: &Path) -> Result<ImageInfo, String> {
    let data = std::fs::read(path).map_err(|e| format!("obraz {}: {e}", path.display()))?;
    if data.is_empty() {
        return Err(format!("obraz {} jest pusty", path.display()));
    }
    Ok(ImageInfo {
        size: data.len() as u64,
        sha256: crate::autopsy::sha256_hex(&data),
        kind: image_kind(&data[..data.len().min(16)]),
    })
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Opts {
    pub dry_run: bool,
    pub confirm: Option<String>,
    pub serial: Option<String>,
    pub rest: Vec<String>,
}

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
                opts.confirm = Some(
                    args.get(i + 1)
                        .ok_or("--confirm wymaga seriala urządzenia")?
                        .clone(),
                );
                i += 1;
            }
            "-s" | "--serial" => {
                opts.serial = Some(args.get(i + 1).ok_or("-s/--serial wymaga seriala")?.clone());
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
    if opts
        .serial
        .as_deref()
        .is_some_and(|s| s.is_empty() || s.len() > 128 || s.bytes().any(|b| b <= b' ' || b == 0x7f))
        || opts
            .confirm
            .as_deref()
            .is_some_and(|s| s.len() > 128 || s.bytes().any(|b| b <= b' ' || b == 0x7f))
    {
        return Err("cola android: invalid serial".into());
    }
    Ok(opts)
}

pub fn check_confirmation(opts: &Opts, detected: Option<&str>) -> Result<(), String> {
    if opts.dry_run {
        return Ok(());
    }
    let expected = detected.or(opts.serial.as_deref());
    match (&opts.confirm, expected) {
        (Some(c), Some(e)) if c == e => Ok(()),
        (Some(c), None) if !c.is_empty() => Ok(()),
        (Some(_), Some(e)) => Err(format!(
            "cola flash: potwierdzenie nie zgadza się z serialem ({e}); wstrzymane"
        )),
        _ => Err(
            "cola flash: flashowanie wymaga potwierdzenia własnego urządzenia: \
             --confirm <serial> (serial z `cola flash devices`) albo --dry-run"
                .into(),
        ),
    }
}

fn confirm_interactive(opts: &Opts, detected: Option<&str>) -> Result<(), String> {
    if check_confirmation(opts, detected).is_ok() || !std::io::stdin().is_terminal() {
        return check_confirmation(opts, detected);
    }
    let expected = detected.or(opts.serial.as_deref()).unwrap_or("");
    eprint!(
        "FLASH własnego urządzenia{}: wpisz serial, aby potwierdzić: ",
        if expected.is_empty() {
            String::new()
        } else {
            format!(" ({expected})")
        }
    );
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let typed = line.trim();
    if !typed.is_empty() && (expected.is_empty() || typed == expected) {
        Ok(())
    } else {
        Err("cola flash: potwierdzenie nie zgadza się; wstrzymane".into())
    }
}

pub fn run_tool(program: &Path, args: &[String], root: &Path) -> Result<i32, String> {
    eprintln!("[cola:android] {} {}", program.display(), args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("cola: {}: {e}", program.display()))?;
    Ok(status.code().unwrap_or(1))
}

fn capture(program: &Path, args: &[&str], root: &Path) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub const ANDROID_HELP_PL: &str = "\
ANDROID-TOOLS (adb/fastboot/heimdall/usb_modeswitch/putty):
  cola apk build|check        cargo-apk (jak dotychczas)
  cola apk install [-s SERIAL] [--dry-run] [PLIK.apk]
                              build (bez PLIK.apk) + adb install -r
  cola apk run [-s SERIAL] [--dry-run] [--activity AKTYWNOŚĆ]
                              build + adb install + adb shell am start
                              (aktywność z --activity albo manifestu)
  cola android tools|devices|install|shell|logcat|reboot|push|pull
  cola flash devices|info     fastboot/heimdall, tylko odczyt
  cola flash PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]
  cola flash heimdall PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]
  cola flash heimdall pit     heimdall print-pit (odczyt)
  cola serial list|open [PORT] [BAUD]|plink HOST|--serial PORT [BAUD]
  cola usb [switch -v VID -p PID ...]   lsusb / usb_modeswitch
  Flash: allowlista partycji, SHA-256 obrazu, potwierdzenie serialem;
  unlock/FRP/erase/wipe/firehose odrzucane (bez bypassów blokad).
  Instalacja: rdza install android-tools heimdall usb-modeswitch putty picocom";

pub const ANDROID_HELP_EN: &str = "\
ANDROID-TOOLS (adb/fastboot/heimdall/usb_modeswitch/putty):
  cola apk build|check        cargo-apk (as before)
  cola apk install [-s SERIAL] [--dry-run] [FILE.apk]
                              build (without FILE.apk) + adb install -r
  cola apk run [-s SERIAL] [--dry-run] [--activity ACTIVITY]
                              build + adb install + adb shell am start
  cola android tools|devices|install|shell|logcat|reboot|push|pull
  cola flash devices|info     fastboot/heimdall, read-only
  cola flash PARTITION IMAGE [--confirm SERIAL] [--dry-run]
  cola flash heimdall PARTITION IMAGE [--confirm SERIAL] [--dry-run]
  cola flash heimdall pit     heimdall print-pit (read-only)
  cola serial list|open [PORT] [BAUD]|plink HOST|--serial PORT [BAUD]
  cola usb [switch -v VID -p PID ...]   lsusb / usb_modeswitch
  Flash: partition allowlist, image SHA-256, serial confirmation;
  unlock/FRP/erase/wipe/firehose rejected (no lock bypasses).
  Install: rdza install android-tools heimdall usb-modeswitch putty picocom";

fn print_tools() {
    for t in TOOLS {
        match find_binary(t.binaries) {
            Some(p) => println!("{:<16} {}", t.name, p.display()),
            None => println!("{:<16} BRAK — {}", t.name, t.install),
        }
    }
}

fn print_devices(root: &Path) -> Result<i32, String> {
    let mut any = false;
    if let Some(adb) = find_binary(tool("adb").unwrap().binaries) {
        any = true;
        println!("adb ({}):", adb.display());
        if let Some(text) = capture(&adb, &["devices", "-l"], root) {
            let devs = parse_adb_devices(&text);
            if devs.is_empty() {
                println!("  (brak urządzeń; włącz debugowanie USB)");
            }
            for d in devs {
                println!("  {}  {}  {}", d.serial, d.state, d.detail);
            }
        }
    }
    if let Some(fb) = find_binary(tool("fastboot").unwrap().binaries) {
        any = true;
        println!("fastboot ({}):", fb.display());
        if let Some(text) = capture(&fb, &["devices"], root) {
            let devs = parse_fastboot_devices(&text);
            if devs.is_empty() {
                println!("  (brak urządzeń w trybie fastboot)");
            }
            for d in devs {
                println!("  {}  {}", d.serial, d.state);
            }
        }
    }
    if !any {
        return Err(missing("adb"));
    }
    Ok(0)
}

/// `cola android ...` — adb wrapper jak ZLOM `android`.
pub fn android_command(root: &Path, args: &[String]) -> Result<i32, String> {
    let sub = args.first().map(String::as_str).unwrap_or("tools");
    match sub {
        "-h" | "--help" | "help" => {
            println!("{ANDROID_HELP_PL}");
            Ok(0)
        }
        "tools" => {
            print_tools();
            Ok(0)
        }
        "devices" => print_devices(root),
        "install" | "shell" | "logcat" | "reboot" | "push" | "pull" => {
            let opts = parse_opts(&args[1..])?;
            if let Some(why) = dangerous_reason(&opts.rest) {
                return Err(format!("cola android {sub}: odrzucone ({why})"));
            }
            if sub == "install"
                && !opts
                    .rest
                    .first()
                    .is_some_and(|apk| Path::new(apk).is_file())
            {
                return Err("cola android install: podaj istniejący plik .apk".into());
            }
            let adb = find_binary(tool("adb").unwrap().binaries).ok_or_else(|| missing("adb"))?;
            let mut full: Vec<String> = Vec::new();
            if let Some(s) = &opts.serial {
                full.push("-s".into());
                full.push(s.clone());
            }
            match sub {
                "install" => full.extend(["install".into(), "-r".into()]),
                other => full.push(other.into()),
            }
            full.extend(opts.rest.iter().cloned());
            if opts.dry_run {
                println!("+ {} {}", adb.display(), full.join(" "));
                return Ok(0);
            }
            run_tool(&adb, &full, root)
        }
        other => Err(format!("cola android: nieznana komenda `{other}`")),
    }
}

/// adb install gotowego APK (cola apk install/run).
pub fn adb_install(root: &Path, apk: &Path, opts: &Opts) -> Result<i32, String> {
    let adb = find_binary(tool("adb").unwrap().binaries).ok_or_else(|| missing("adb"))?;
    let mut full: Vec<String> = Vec::new();
    if let Some(s) = &opts.serial {
        full.push("-s".into());
        full.push(s.clone());
    }
    full.extend([
        "install".into(),
        "-r".into(),
        apk.to_string_lossy().into_owned(),
    ]);
    if opts.dry_run {
        println!("+ {} {}", adb.display(), full.join(" "));
        return Ok(0);
    }
    run_tool(&adb, &full, root)
}

/// adb shell am start -n <aktywność> (cola apk run).
pub fn valid_activity(activity: &str) -> bool {
    // adb shell łączy argumenty w komendę shella urządzenia:
    // aktywność z manifestu/CLI z `;`/`$()` byłaby wstrzyknięciem.
    let Some((pkg, act)) = activity.split_once('/') else {
        return false;
    };
    !pkg.is_empty()
        && !act.is_empty()
        && activity.len() <= 255
        && activity
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'$'))
        && !activity.contains("..")
}

pub fn adb_start(root: &Path, activity: &str, opts: &Opts) -> Result<i32, String> {
    if !valid_activity(activity) {
        return Err(format!("cola apk run: invalid activity {activity:?}"));
    }
    let adb = find_binary(tool("adb").unwrap().binaries).ok_or_else(|| missing("adb"))?;
    let mut full: Vec<String> = Vec::new();
    if let Some(s) = &opts.serial {
        full.push("-s".into());
        full.push(s.clone());
    }
    full.extend([
        "shell".into(),
        "am".into(),
        "start".into(),
        "-n".into(),
        activity.into(),
    ]);
    if opts.dry_run {
        println!("+ {} {}", adb.display(), full.join(" "));
        return Ok(0);
    }
    run_tool(&adb, &full, root)
}

/// Pakiet/aktywność z AndroidManifest.xml albo Cargo.toml
/// ([package.metadata.android] package = "...").
pub fn apk_activity(root: &Path) -> Option<String> {
    for name in ["AndroidManifest.xml", "android/AndroidManifest.xml"] {
        if let Ok(text) = std::fs::read_to_string(root.join(name)) {
            if let Some(pkg) = attr(&text, "package") {
                // Pierwsza aktywność z MAIN/LAUNCHER: uproszczenie —
                // android:name pierwszej <activity.
                if let Some(pos) = text.find("<activity") {
                    if let Some(act) = attr(&text[pos..], "android:name") {
                        let act = if act.starts_with('.') {
                            format!("{pkg}{act}")
                        } else {
                            act
                        };
                        return Some(format!("{pkg}/{act}"));
                    }
                }
                return Some(format!("{pkg}/.MainActivity"));
            }
        }
    }
    let cargo = std::fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let mut in_android = false;
    for line in cargo.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_android = line == "[package.metadata.android]";
            continue;
        }
        if in_android {
            if let Some(v) = line.strip_prefix("package") {
                if let Some(pkg) = v.split('"').nth(1) {
                    return Some(format!("{pkg}/.MainActivity"));
                }
            }
        }
    }
    None
}

fn attr(text: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = text.find(&needle)? + needle.len();
    let end = text[start..].find('"')? + start;
    Some(text[start..end].to_string())
}

/// `cola flash ...`
pub fn flash_command(root: &Path, args: &[String]) -> Result<i32, String> {
    let sub = args.first().map(String::as_str).unwrap_or("devices");
    match sub {
        "-h" | "--help" | "help" => {
            println!("{ANDROID_HELP_PL}");
            Ok(0)
        }
        "devices" => {
            let code = print_devices(root);
            if let Some(h) = find_binary(tool("heimdall").unwrap().binaries) {
                println!("heimdall ({}):", h.display());
                let _ = run_tool(&h, &["detect".into()], root);
            }
            code
        }
        "info" => {
            let opts = parse_opts(&args[1..])?;
            let fb = find_binary(tool("fastboot").unwrap().binaries)
                .ok_or_else(|| missing("fastboot"))?;
            let mut full: Vec<String> = Vec::new();
            if let Some(s) = &opts.serial {
                full.push("-s".into());
                full.push(s.clone());
            }
            full.extend(["getvar".into(), "all".into()]);
            if opts.dry_run {
                println!("+ {} {}", fb.display(), full.join(" "));
                return Ok(0);
            }
            run_tool(&fb, &full, root)
        }
        "heimdall" => {
            let rest = &args[1..];
            if rest.first().map(String::as_str) == Some("pit") {
                let h = find_binary(tool("heimdall").unwrap().binaries)
                    .ok_or_else(|| missing("heimdall"))?;
                return run_tool(&h, &["print-pit".into()], root);
            }
            flash_image(root, rest, true)
        }
        _ => flash_image(root, args, false),
    }
}

fn flash_image(root: &Path, args: &[String], heimdall: bool) -> Result<i32, String> {
    let opts = parse_opts(args)?;
    if let Some(why) = dangerous_reason(&opts.rest) {
        return Err(format!(
            "cola flash: odrzucone ({why}); bez bypassów blokad"
        ));
    }
    let (Some(partition), Some(image)) = (opts.rest.first(), opts.rest.get(1)) else {
        return Err(
            "cola flash: użycie: cola flash [heimdall] PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]"
                .into(),
        );
    };
    validate_partition(partition)?;
    let info = inspect_image(&root.join(image))?;
    println!(
        "obraz: {image} ({} B, {}, sha256:{})",
        info.size, info.kind, info.sha256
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
    let Some(bin) = find_binary(tool(tool_name).unwrap().binaries) else {
        if opts.dry_run {
            println!("+ {tool_name} {} (dry-run, brak narzędzia)", full.join(" "));
            return Ok(0);
        }
        return Err(missing(tool_name));
    };
    println!("+ {} {}", bin.display(), full.join(" "));
    if opts.dry_run {
        println!("dry-run: nic nie flashuję");
        return Ok(0);
    }
    let detected = if heimdall {
        opts.serial.clone()
    } else {
        capture(&bin, &["devices"], root)
            .and_then(|t| parse_fastboot_devices(&t).into_iter().next())
            .map(|d| d.serial)
    };
    confirm_interactive(&opts, detected.as_deref())?;
    run_tool(&bin, &full, root)
}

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

/// `cola serial ...`
pub fn serial_command(root: &Path, args: &[String]) -> Result<i32, String> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "-h" | "--help" | "help" => {
            println!("{ANDROID_HELP_PL}");
            Ok(0)
        }
        "list" => {
            let ports = serial_ports();
            if ports.is_empty() {
                println!("(brak portów serial w /dev; adapter USB-serial przez OTG)");
            }
            for p in ports {
                println!("{}", p.display());
            }
            Ok(0)
        }
        "open" => {
            let opts = parse_opts(&args[1..])?;
            let port = match opts.rest.first() {
                Some(p) => p.clone(),
                None => serial_ports()
                    .into_iter()
                    .next()
                    .map(|p| p.to_string_lossy().into_owned())
                    .ok_or("cola serial open: brak portu; patrz cola serial list")?,
            };
            let baud = opts.rest.get(1).map(String::as_str).unwrap_or("115200");
            if !valid_baud(baud) {
                return Err(format!("cola serial open: nieprawidłowy baud `{baud}`"));
            }
            for (bin_name, argv) in [
                ("picocom", vec!["-b".into(), baud.into(), port.clone()]),
                (
                    "minicom",
                    vec!["-b".into(), baud.into(), "-D".into(), port.clone()],
                ),
                ("screen", vec![port.clone(), baud.into()]),
            ] {
                if let Some(bin) = find_binary(&[bin_name]) {
                    if opts.dry_run {
                        println!("+ {} {}", bin.display(), argv.join(" "));
                        return Ok(0);
                    }
                    return run_tool(&bin, &argv, root);
                }
            }
            Err(missing("picocom"))
        }
        "plink" | "putty" => {
            // --serial to opcja plinka, nie wrappera.
            let mut opts = Opts::default();
            for a in &args[1..] {
                if a == "--dry-run" {
                    opts.dry_run = true;
                } else {
                    opts.rest.push(a.clone());
                }
            }
            if opts.rest.is_empty() {
                return Err(
                    "cola serial plink: użycie: cola serial plink HOST | --serial PORT [BAUD]"
                        .into(),
                );
            }
            let mut argv: Vec<String> = Vec::new();
            if opts.rest.first().map(String::as_str) == Some("--serial") {
                let port = opts
                    .rest
                    .get(1)
                    .ok_or("cola serial plink --serial: podaj port")?;
                let baud = opts.rest.get(2).map(String::as_str).unwrap_or("115200");
                if !valid_baud(baud) {
                    return Err(format!("cola serial plink: nieprawidłowy baud `{baud}`"));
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
            let Some(bin) = find_binary(tool("plink").unwrap().binaries) else {
                if opts.dry_run {
                    println!("+ plink {} (dry-run, brak narzędzia)", argv.join(" "));
                    return Ok(0);
                }
                return Err(missing("plink"));
            };
            if opts.dry_run {
                println!("+ {} {}", bin.display(), argv.join(" "));
                return Ok(0);
            }
            run_tool(&bin, &argv, root)
        }
        other => Err(format!("cola serial: nieznana komenda `{other}`")),
    }
}

/// `cola usb [switch ...]`
pub fn usb_command(root: &Path, args: &[String]) -> Result<i32, String> {
    match args.first().map(String::as_str) {
        None | Some("list") => {
            let lsusb = find_binary(&["lsusb"])
                .ok_or("cola usb: brak lsusb (rdza install usbutils / apt install usbutils)")?;
            run_tool(&lsusb, &[], root)
        }
        Some("-h" | "--help" | "help") => {
            println!("{ANDROID_HELP_PL}");
            Ok(0)
        }
        Some("switch") => {
            let opts = parse_opts(&args[1..])?;
            if opts.rest.is_empty() {
                return Err(
                    "cola usb switch: podaj -v VID -p PID (z `cola usb`), np. -v 12d1 -p 14fe -J"
                        .into(),
                );
            }
            let Some(bin) = find_binary(tool("usb_modeswitch").unwrap().binaries) else {
                if opts.dry_run {
                    println!(
                        "+ usb_modeswitch {} (dry-run, brak narzędzia)",
                        opts.rest.join(" ")
                    );
                    return Ok(0);
                }
                return Err(missing("usb_modeswitch"));
            };
            if opts.dry_run {
                println!("+ {} {}", bin.display(), opts.rest.join(" "));
                return Ok(0);
            }
            run_tool(&bin, &opts.rest, root)
        }
        Some(other) => Err(format!("cola usb: nieznana komenda `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn activity_validation_blocks_shell_injection() {
        assert!(valid_activity("pl.example.app/.MainActivity"));
        assert!(!valid_activity("pl.example.app/.Main;rm -rf /"));
        assert!(!valid_activity("$(reboot)"));
        assert!(!valid_activity("no-slash"));
    }

    #[test]
    fn parse_devices() {
        let adb = parse_adb_devices("List of devices attached\nABC\tdevice model:Pixel\n");
        assert_eq!(adb[0].serial, "ABC");
        assert_eq!(
            parse_fastboot_devices("ABC\tfastboot\n")[0].state,
            "fastboot"
        );
    }

    #[test]
    fn safety_rules() {
        assert!(validate_partition("boot_a").is_ok());
        assert!(validate_partition("frp").is_err());
        assert!(dangerous_reason(&args(&["flashing", "unlock"])).is_some());
        assert!(dangerous_reason(&args(&["flash", "boot", "b.img"])).is_none());
        let o = parse_opts(&args(&["boot", "b.img", "--confirm=ABC"])).unwrap();
        assert!(check_confirmation(&o, Some("ABC")).is_ok());
        assert!(check_confirmation(&o, Some("XYZ")).is_err());
    }

    #[test]
    fn activity_from_cargo_toml() {
        let dir = std::env::temp_dir().join(format!("cola-android-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"x\"\n[package.metadata.android]\npackage = \"pl.armani.app\"\n",
        )
        .unwrap();
        assert_eq!(
            apk_activity(&dir).as_deref(),
            Some("pl.armani.app/.MainActivity")
        );
        std::fs::write(
            dir.join("AndroidManifest.xml"),
            "<manifest package=\"pl.armani.app\"><application>\
             <activity android:name=\".Start\"/></application></manifest>",
        )
        .unwrap();
        assert_eq!(
            apk_activity(&dir).as_deref(),
            Some("pl.armani.app/pl.armani.app.Start")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_and_baud() {
        assert_eq!(image_kind(b"ANDROID!x"), "android boot image");
        assert!(valid_baud("115200") && !valid_baud("123"));
        assert!(tool("adb").unwrap().install.contains("android-tools"));
    }
}
