//! zlom-usb — CLI zarządzania USB (rdzeń Rust + rdzeń MOULD).
//!
//! Akcje zmieniające stan (mount/umount/eject/modeswitch/format)
//! wymagają potwierdzenia: interakcyjnie wpisania nazwy urządzenia
//! (format: `FORMAT /dev/...` plus `--confirm-device`), albo `--yes`
//! dla mount/umount/eject/modeswitch. `--dry-run` tylko pokazuje
//! komendę. Bez terminala i bez `--yes` akcja jest odrzucana.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;
use zlom_usb::json::Value;
use zlom_usb::{
    find_device, human_size, merge_lsusb, plan_eject, plan_format, plan_modeswitch, plan_mount,
    plan_umount, run_capped, scan, tools_status, which, BlockDev, ModeswitchOpts, Planned, Roots,
    Snapshot, UsbDevice,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "zlom-usb {VERSION} — urządzenia USB ZLOM (rdzeń Rust + rdzeń MOULD)

Użycie: zlom-usb [--json] <komenda> [argumenty]
Źródło: /sys/bus/usb/devices (+ lsusb, gdy jest), /sys/class/block,
/proc/mounts. Nadpisanie: ZLOM_USB_SYSFS, ZLOM_USB_BLOCK_SYSFS,
ZLOM_USB_MOUNTS (testy/Termux). --json = wyjście JSON.

LISTA I INFO:
  list [--removable|--storage|--android]   urządzenia USB
  info <selektor>            szczegóły (selektor: 1-2, vid:pid,
                             bus:dev, numer seryjny, /dev/sdb1)
  block                      urządzenia blokowe (removable/USB)
  detect                     Android ADB/fastboot, Heimdall,
                             modemy modeswitch + narzędzia
  tools                      lsusb/udisksctl/adb/fastboot/...

NOŚNIKI REMOVABLE (udisksctl, z potwierdzeniem):
  mount /dev/sdb1 [--yes] [--dry-run]
  umount /dev/sdb1 [--yes] [--dry-run]
  eject /dev/sdb [--yes] [--dry-run]     power-off całego dysku

MODEM I FORMAT:
  modeswitch <selektor> [--message-content HEX|--config PLIK|--eject]
                        [--yes] [--dry-run]
  format /dev/sdb1 --fs ext4|vfat|exfat|ntfs [--label ETYKIETA]
         --confirm-device /dev/sdb1 [--dry-run]
         (kasuje dane; wymaga też wpisania FORMAT /dev/sdb1)

RDZEŃ MOULD:
  mould check|info|emit|run <plik.mould>

INNE:
  -h, --help                 --version

Bezpieczeństwo: mount/umount/eject/format tylko dla nośników
removable albo pod USB, nigdy dla dysku systemowego; format bez
--confirm-device zgodnego z urządzeniem jest odrzucany. Program
nie flashuje telefonów — adb/fastboot/heimdall tylko wykrywa."
    )
}

struct Opts {
    json: bool,
    yes: bool,
    dry_run: bool,
    args: Vec<String>,
    fs: Option<String>,
    label: Option<String>,
    confirm_device: Option<String>,
    message: Option<String>,
    config: Option<PathBuf>,
    eject_flag: bool,
    filter: Option<String>,
}

fn parse_opts(argv: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        json: false,
        yes: false,
        dry_run: false,
        args: Vec::new(),
        fs: None,
        label: None,
        confirm_device: None,
        message: None,
        config: None,
        eject_flag: false,
        filter: None,
    };
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        let mut take = |o: &mut Opts, what: &str| -> Result<String, String> {
            i += 1;
            let _ = o;
            argv.get(i)
                .cloned()
                .ok_or_else(|| format!("{what} wymaga wartości"))
        };
        match a.as_str() {
            "--json" => o.json = true,
            "--yes" | "-y" => o.yes = true,
            "--dry-run" | "-n" => o.dry_run = true,
            "--eject" => o.eject_flag = true,
            "--removable" => o.filter = Some("removable".into()),
            "--storage" => o.filter = Some("storage".into()),
            "--android" => o.filter = Some("android".into()),
            "--fs" => o.fs = Some(take(&mut o, "--fs")?),
            "--label" => o.label = Some(take(&mut o, "--label")?),
            "--confirm-device" => o.confirm_device = Some(take(&mut o, "--confirm-device")?),
            "--message-content" => o.message = Some(take(&mut o, "--message-content")?),
            "--config" => o.config = Some(PathBuf::from(take(&mut o, "--config")?)),
            _ if a.starts_with("--fs=") => o.fs = Some(a[5..].to_string()),
            _ if a.starts_with("--label=") => o.label = Some(a[8..].to_string()),
            _ if a.starts_with("--confirm-device=") => {
                o.confirm_device = Some(a["--confirm-device=".len()..].to_string())
            }
            _ if a.starts_with("--message-content=") => {
                o.message = Some(a["--message-content=".len()..].to_string())
            }
            _ if a.starts_with("--config=") => o.config = Some(PathBuf::from(&a[9..])),
            _ => o.args.push(a.clone()),
        }
        i += 1;
    }
    Ok(o)
}

fn emit(json: bool, human: String, value: Value) {
    if json {
        println!(
            "{}",
            Value::obj(vec![("ok", Value::Bool(true)), ("result", value)]).to_json()
        );
    } else if !human.is_empty() {
        println!("{human}");
    }
}

fn path_var() -> String {
    std::env::var("PATH").unwrap_or_default()
}

/// Skan + wzbogacenie lsusb, gdy narzędzie jest w PATH.
fn snapshot() -> (Snapshot, bool) {
    let roots = Roots::from_env();
    let mut snap = scan(&roots);
    let mut lsusb_used = false;
    if which("lsusb", &path_var()).is_some() {
        if let Ok(out) = run_capped("lsusb", &[], Duration::from_secs(10)) {
            if out.success {
                merge_lsusb(&mut snap.devices, &out.stdout);
                lsusb_used = true;
            }
        }
    }
    (snap, lsusb_used)
}

fn device_line(d: &UsbDevice) -> String {
    let mut s = format!("{}  {}  {}", d.name, d.id(), d.display_name());
    if let (Some(b), Some(n)) = (d.bus, d.dev) {
        s.push_str(&format!("  [bus {b} dev {n}]"));
    }
    if let Some(sp) = &d.speed_mbps {
        s.push_str(&format!("  {sp} Mb/s"));
    }
    if !d.tags.is_empty() {
        s.push_str(&format!("  <{}>", d.tags.join(",")));
    }
    for b in &d.blocks {
        s.push_str(&format!("\n    {} {}", b.path, block_note(b)));
    }
    s
}

fn block_note(b: &BlockDev) -> String {
    let mut parts = Vec::new();
    if let Some(sz) = b.size_bytes {
        parts.push(human_size(sz));
    }
    if b.removable {
        parts.push("removable".into());
    }
    if b.partition {
        parts.push("partycja".into());
    }
    match &b.mountpoint {
        Some(m) => parts.push(format!(
            "zamontowane: {m}{}",
            b.fstype
                .as_deref()
                .map(|f| format!(" ({f})"))
                .unwrap_or_default()
        )),
        None => parts.push("niezamontowane".into()),
    }
    parts.join(", ")
}

fn device_detail(d: &UsbDevice) -> String {
    let mut lines = vec![
        format!("nazwa sysfs: {}", d.name),
        format!("VID:PID: {}", d.id()),
        format!("nazwa: {}", d.display_name()),
    ];
    let mut opt = |label: &str, v: &Option<String>| {
        if let Some(v) = v {
            lines.push(format!("{label}: {v}"));
        }
    };
    opt("producent", &d.manufacturer);
    opt("produkt", &d.product);
    opt("numer seryjny", &d.serial);
    opt("klasa urządzenia", &d.device_class);
    opt("prędkość Mb/s", &d.speed_mbps);
    opt("wersja USB", &d.version);
    opt("max power", &d.max_power);
    opt("nazwa lsusb", &d.lsusb_name);
    if let (Some(b), Some(n)) = (d.bus, d.dev) {
        lines.push(format!("bus/dev: {b}/{n}"));
    }
    if let Some(a) = d.authorized {
        lines.push(format!("authorized: {}", if a { "tak" } else { "nie" }));
    }
    if !d.tags.is_empty() {
        lines.push(format!("tagi: {}", d.tags.join(", ")));
    }
    for i in &d.interfaces {
        lines.push(format!(
            "interfejs {}: klasa {}/{}/{} sterownik {}",
            i.name,
            i.class.as_deref().unwrap_or("?"),
            i.subclass.as_deref().unwrap_or("?"),
            i.protocol.as_deref().unwrap_or("?"),
            i.driver.as_deref().unwrap_or("-")
        ));
    }
    for b in &d.blocks {
        lines.push(format!("blok {}: {}", b.path, block_note(b)));
    }
    lines.join("\n")
}

/// Potwierdzenie akcji: --yes albo wpisanie dokładnej frazy.
/// Bez terminala i bez --yes: odmowa (skrypt nie zgadnie zgody).
fn confirm(opts: &Opts, phrase: &str, what: &str) -> Result<(), String> {
    if opts.dry_run {
        return Ok(());
    }
    if opts.yes && !phrase.starts_with("FORMAT ") {
        return Ok(());
    }
    // format: --yes NIE wystarcza, frazę trzeba wpisać ręcznie
    if !std::io::stdin().is_terminal() {
        return Err(format!(
            "{what}: brak terminala do potwierdzenia; użyj --yes{}",
            if phrase.starts_with("FORMAT ") {
                " (format i tak wymaga wpisania frazy w terminalu)"
            } else {
                ""
            }
        ));
    }
    eprint!("{what}\nWpisz dokładnie: {phrase}\n> ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.trim() == phrase {
        Ok(())
    } else {
        Err("potwierdzenie nie zgadza się — anulowano, nic nie wykonano".into())
    }
}

fn execute(opts: &Opts, plan: &Planned, phrase: &str) -> Result<(String, Value), String> {
    if opts.dry_run {
        return Ok((
            format!("[dry-run] {}\n{}", plan.description, plan.command_line()),
            Value::obj(vec![
                ("dry_run", Value::Bool(true)),
                ("plan", plan.to_value()),
            ]),
        ));
    }
    confirm(opts, phrase, &plan.description)?;
    if which(&plan.program, &path_var()).is_none() {
        return Err(format!(
            "brak narzędzia {} w PATH; komenda byłaby: {}",
            plan.program,
            plan.command_line()
        ));
    }
    let out = run_capped(&plan.program, &plan.args, Duration::from_secs(60))?;
    let human = format!(
        "{}\n$ {}\n{}{}",
        plan.description,
        plan.command_line(),
        out.stdout.trim_end(),
        if out.stderr.trim().is_empty() {
            String::new()
        } else {
            format!("\n{}", out.stderr.trim_end())
        }
    );
    let value = Value::obj(vec![
        ("plan", plan.to_value()),
        ("success", Value::Bool(out.success)),
        (
            "code",
            out.code
                .map(|c| Value::Num(c as i64))
                .unwrap_or(Value::Null),
        ),
        ("stdout", Value::s(out.stdout.trim_end())),
        ("stderr", Value::s(out.stderr.trim_end())),
    ]);
    if out.success {
        Ok((human, value))
    } else {
        Err(format!(
            "{} zakończyło się błędem (kod {}): {}",
            plan.program,
            out.code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "?".into()),
            out.stderr.trim()
        ))
    }
}

fn need<'a>(args: &'a [String], idx: usize, what: &str) -> Result<&'a str, String> {
    args.get(idx)
        .map(String::as_str)
        .ok_or_else(|| format!("brak argumentu: {what}\n\n{}", usage()))
}

fn run(opts: &Opts) -> Result<(String, Value), String> {
    let cmd = opts.args.first().map(String::as_str).unwrap_or("list");
    match cmd {
        "-h" | "--help" | "help" => Ok((usage(), Value::s(&usage()))),
        "--version" | "-V" | "version" => Ok((format!("zlom-usb {VERSION}"), Value::s(VERSION))),
        "mould" => {
            let out = zlom_usb::mould_core::mould_command(&opts.args[1..])?;
            Ok((out.clone(), Value::s(&out)))
        }
        "tools" => {
            let tools = tools_status(&path_var());
            let human = tools
                .iter()
                .map(|(n, p)| match p {
                    Some(p) => format!("{n}: {}", p.display()),
                    None => format!("{n}: brak"),
                })
                .collect::<Vec<_>>()
                .join("\n");
            let value = Value::Obj(
                tools
                    .iter()
                    .map(|(n, p)| {
                        (
                            n.clone(),
                            p.as_ref()
                                .map(|p| Value::s(&p.to_string_lossy()))
                                .unwrap_or(Value::Null),
                        )
                    })
                    .collect(),
            );
            Ok((human, value))
        }
        "list" | "ls" => {
            let (snap, lsusb_used) = snapshot();
            let devices: Vec<&UsbDevice> = snap
                .devices
                .iter()
                .filter(|d| match opts.filter.as_deref() {
                    Some("removable") => d.blocks.iter().any(|b| b.removable),
                    Some("storage") => d.tags.iter().any(|t| t == "mass-storage"),
                    Some("android") => d.tags.iter().any(|t| t == "android"),
                    _ => true,
                })
                .collect();
            let mut human = if devices.is_empty() {
                if snap.usb_root_present {
                    "brak urządzeń USB".to_string()
                } else {
                    "brak /sys/bus/usb/devices (Termux/Android bez sysfs USB?)".to_string()
                }
            } else {
                devices
                    .iter()
                    .map(|d| device_line(d))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            if !lsusb_used {
                human.push_str("\n(lsusb niedostępne — tylko sysfs)");
            }
            let value = Value::obj(vec![
                ("usb_root_present", Value::Bool(snap.usb_root_present)),
                ("lsusb_used", Value::Bool(lsusb_used)),
                (
                    "devices",
                    Value::Arr(devices.iter().map(|d| d.to_value()).collect()),
                ),
            ]);
            Ok((human, value))
        }
        "info" => {
            let (snap, _) = snapshot();
            let d = find_device(&snap.devices, need(&opts.args, 1, "selektor")?)?;
            Ok((device_detail(d), d.to_value()))
        }
        "block" | "blocks" => {
            let (snap, _) = snapshot();
            let blocks: Vec<&BlockDev> = snap
                .blocks
                .iter()
                .filter(|b| b.removable || b.usb_device.is_some())
                .collect();
            let human = if blocks.is_empty() {
                "brak nośników removable/USB".to_string()
            } else {
                blocks
                    .iter()
                    .map(|b| format!("{}  {}", b.path, block_note(b)))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Ok((
                human,
                Value::Arr(blocks.iter().map(|b| b.to_value()).collect()),
            ))
        }
        "detect" | "android" => {
            let (snap, _) = snapshot();
            let interesting: Vec<&UsbDevice> = snap
                .devices
                .iter()
                .filter(|d| {
                    d.tags.iter().any(|t| {
                        t.starts_with("android")
                            || t == "heimdall-download"
                            || t == "modem-modeswitch-candidate"
                    })
                })
                .collect();
            let tools = tools_status(&path_var());
            let tool = |n: &str| {
                tools
                    .iter()
                    .find(|(t, _)| t == n)
                    .map(|(_, p)| p.is_some())
                    .unwrap_or(false)
            };
            let mut lines = Vec::new();
            if interesting.is_empty() {
                lines.push("nie wykryto Androida/fastboot/Heimdalla ani modemu modeswitch".into());
            }
            for d in &interesting {
                lines.push(device_line(d));
                if d.tags.iter().any(|t| t == "android-adb") {
                    lines.push(format!(
                        "  -> ADB: {} (zlom-usb nie wysyła komend adb)",
                        if tool("adb") {
                            "adb jest w PATH"
                        } else {
                            "brak adb w PATH"
                        }
                    ));
                }
                if d.tags.iter().any(|t| t == "android-fastboot") {
                    lines.push(format!(
                        "  -> fastboot/bootloader: {} (bez flashowania)",
                        if tool("fastboot") {
                            "fastboot jest w PATH"
                        } else {
                            "brak fastboot w PATH"
                        }
                    ));
                }
                if d.tags.iter().any(|t| t == "heimdall-download") {
                    lines.push(format!(
                        "  -> Samsung download mode: {} (bez flashowania)",
                        if tool("heimdall") {
                            "heimdall jest w PATH"
                        } else {
                            "brak heimdall w PATH"
                        }
                    ));
                }
                if d.tags.iter().any(|t| t == "modem-modeswitch-candidate") {
                    lines.push(format!(
                        "  -> modem jako pamięć: zlom-usb modeswitch {} --dry-run",
                        d.id()
                    ));
                }
            }
            let value = Value::obj(vec![
                (
                    "devices",
                    Value::Arr(interesting.iter().map(|d| d.to_value()).collect()),
                ),
                (
                    "tools",
                    Value::Obj(
                        tools
                            .iter()
                            .map(|(n, p)| (n.clone(), Value::Bool(p.is_some())))
                            .collect(),
                    ),
                ),
            ]);
            Ok((lines.join("\n"), value))
        }
        "mount" => {
            let (snap, _) = snapshot();
            let plan = plan_mount(&snap.blocks, need(&opts.args, 1, "/dev/...")?)?;
            let phrase = plan.device.clone();
            execute(opts, &plan, &phrase)
        }
        "umount" | "unmount" => {
            let (snap, _) = snapshot();
            let plan = plan_umount(&snap.blocks, need(&opts.args, 1, "/dev/...")?)?;
            let phrase = plan.device.clone();
            execute(opts, &plan, &phrase)
        }
        "eject" => {
            let (snap, _) = snapshot();
            let use_udisks = which("udisksctl", &path_var()).is_some();
            let plan = plan_eject(&snap.blocks, need(&opts.args, 1, "/dev/...")?, use_udisks)?;
            let phrase = plan.device.clone();
            execute(opts, &plan, &phrase)
        }
        "modeswitch" => {
            let (snap, _) = snapshot();
            let mopts = ModeswitchOpts {
                message: opts.message.clone(),
                config: opts.config.clone(),
                eject: opts.eject_flag,
            };
            let plan = plan_modeswitch(&snap.devices, need(&opts.args, 1, "selektor")?, &mopts)?;
            let phrase = plan.device.clone();
            execute(opts, &plan, &phrase)
        }
        "format" | "mkfs" => {
            let (snap, _) = snapshot();
            let fs = opts
                .fs
                .as_deref()
                .ok_or("format wymaga --fs ext4|vfat|exfat|ntfs")?;
            let plan = plan_format(
                &snap.blocks,
                need(&opts.args, 1, "/dev/...")?,
                fs,
                opts.label.as_deref(),
                opts.confirm_device.as_deref(),
            )?;
            // --yes świadomie nie omija formatu: confirm() wymaga frazy
            let phrase = format!("FORMAT {}", plan.device);
            execute(opts, &plan, &phrase)
        }
        other => Err(format!("nieznana komenda: {other}\n\n{}", usage())),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    zlom_usb::swapsrv_autostart::ensure_for_args(&argv, "zlom-usb");
    let json = argv.iter().any(|a| a == "--json");
    let opts = match parse_opts(&argv) {
        Ok(o) => o,
        Err(e) => {
            if json {
                println!(
                    "{}",
                    Value::obj(vec![("ok", Value::Bool(false)), ("error", Value::s(&e))]).to_json()
                );
            } else {
                eprintln!("zlom-usb: {e}");
            }
            return ExitCode::from(2);
        }
    };
    match run(&opts) {
        Ok((human, value)) => {
            emit(opts.json, human, value);
            ExitCode::SUCCESS
        }
        Err(e) => {
            if opts.json {
                println!(
                    "{}",
                    Value::obj(vec![("ok", Value::Bool(false)), ("error", Value::s(&e))]).to_json()
                );
            } else {
                eprintln!("zlom-usb: {e}");
            }
            ExitCode::from(1)
        }
    }
}
