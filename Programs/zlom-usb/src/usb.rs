//! Rdzeń Rust ZLOM-USB: skan `/sys/bus/usb/devices`, wzbogacenie
//! o `lsusb` (gdy jest), klasyfikacja urządzeń (Android ADB /
//! fastboot / Heimdall-download / modem do usb_modeswitch),
//! urządzenia blokowe removable i bezpieczne plany akcji
//! (mount/umount/eject przez udisksctl, modeswitch, format).
//!
//! Zasady bezpieczeństwa: akcja na urządzeniu blokowym wolno tylko
//! dla nośnika removable albo podpiętego pod USB, nigdy dla dysku
//! z krytycznym punktem montowania (`/`, `/boot`, ...), a format
//! wymaga `--confirm-device /dev/...` zgodnego co do znaku
//! z urządzeniem (plus potwierdzenia w CLI). Nic tu nie flashuje
//! telefonów: adb/fastboot/heimdall są tylko wykrywane.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::json::Value;

/// Korzenie sysfs/proc; nadpisywalne env (testy, Termux, chroot):
/// `ZLOM_USB_SYSFS`, `ZLOM_USB_BLOCK_SYSFS`, `ZLOM_USB_MOUNTS`.
#[derive(Debug, Clone)]
pub struct Roots {
    pub usb: PathBuf,
    pub block: PathBuf,
    pub mounts: PathBuf,
}

impl Default for Roots {
    fn default() -> Self {
        Roots {
            usb: PathBuf::from("/sys/bus/usb/devices"),
            block: PathBuf::from("/sys/class/block"),
            mounts: PathBuf::from("/proc/mounts"),
        }
    }
}

impl Roots {
    pub fn from_env() -> Roots {
        let d = Roots::default();
        Roots {
            usb: env_path("ZLOM_USB_SYSFS").unwrap_or(d.usb),
            block: env_path("ZLOM_USB_BLOCK_SYSFS").unwrap_or(d.block),
            mounts: env_path("ZLOM_USB_MOUNTS").unwrap_or(d.mounts),
        }
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Interface {
    pub name: String,
    pub class: Option<String>,
    pub subclass: Option<String>,
    pub protocol: Option<String>,
    pub driver: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockDev {
    pub name: String,
    pub path: String,
    pub removable: bool,
    pub partition: bool,
    pub size_bytes: Option<u64>,
    pub mountpoint: Option<String>,
    pub fstype: Option<String>,
    /// Nazwa urządzenia USB w sysfs (np. `1-2`), gdy nośnik jest pod USB.
    pub usb_device: Option<String>,
}

impl BlockDev {
    pub fn to_value(&self) -> Value {
        Value::obj(vec![
            ("name", Value::s(&self.name)),
            ("path", Value::s(&self.path)),
            ("removable", Value::Bool(self.removable)),
            ("partition", Value::Bool(self.partition)),
            (
                "size_bytes",
                self.size_bytes
                    .map(|n| Value::Num(n as i64))
                    .unwrap_or(Value::Null),
            ),
            ("mountpoint", Value::opt(&self.mountpoint)),
            ("fstype", Value::opt(&self.fstype)),
            ("usb_device", Value::opt(&self.usb_device)),
        ])
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsbDevice {
    pub name: String,
    pub vid: String,
    pub pid: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub device_class: Option<String>,
    pub speed_mbps: Option<String>,
    pub bus: Option<u32>,
    pub dev: Option<u32>,
    pub version: Option<String>,
    pub max_power: Option<String>,
    pub authorized: Option<bool>,
    pub interfaces: Vec<Interface>,
    pub blocks: Vec<BlockDev>,
    pub lsusb_name: Option<String>,
    /// Tagi klasyfikacji: android-adb, android-fastboot,
    /// heimdall-download, mass-storage, modem-modeswitch-candidate...
    pub tags: Vec<String>,
}

impl UsbDevice {
    pub fn id(&self) -> String {
        format!("{}:{}", self.vid, self.pid)
    }
    pub fn display_name(&self) -> String {
        let parts: Vec<&str> = [self.manufacturer.as_deref(), self.product.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if !parts.is_empty() {
            parts.join(" ")
        } else if let Some(n) = &self.lsusb_name {
            n.clone()
        } else {
            "(bez nazwy)".into()
        }
    }
    pub fn to_value(&self) -> Value {
        Value::obj(vec![
            ("name", Value::s(&self.name)),
            ("vid", Value::s(&self.vid)),
            ("pid", Value::s(&self.pid)),
            ("id", Value::s(&self.id())),
            ("manufacturer", Value::opt(&self.manufacturer)),
            ("product", Value::opt(&self.product)),
            ("serial", Value::opt(&self.serial)),
            ("device_class", Value::opt(&self.device_class)),
            ("speed_mbps", Value::opt(&self.speed_mbps)),
            (
                "bus",
                self.bus
                    .map(|n| Value::Num(n as i64))
                    .unwrap_or(Value::Null),
            ),
            (
                "dev",
                self.dev
                    .map(|n| Value::Num(n as i64))
                    .unwrap_or(Value::Null),
            ),
            ("version", Value::opt(&self.version)),
            ("max_power", Value::opt(&self.max_power)),
            (
                "authorized",
                self.authorized.map(Value::Bool).unwrap_or(Value::Null),
            ),
            ("lsusb_name", Value::opt(&self.lsusb_name)),
            ("tags", Value::strs(&self.tags)),
            (
                "interfaces",
                Value::Arr(
                    self.interfaces
                        .iter()
                        .map(|i| {
                            Value::obj(vec![
                                ("name", Value::s(&i.name)),
                                ("class", Value::opt(&i.class)),
                                ("subclass", Value::opt(&i.subclass)),
                                ("protocol", Value::opt(&i.protocol)),
                                ("driver", Value::opt(&i.driver)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "blocks",
                Value::Arr(self.blocks.iter().map(|b| b.to_value()).collect()),
            ),
        ])
    }
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub devices: Vec<UsbDevice>,
    pub blocks: Vec<BlockDev>,
    pub usb_root_present: bool,
}

fn read_trim(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut s = String::new();
    f.by_ref().take(4096).read_to_string(&mut s).ok()?;
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Punkty montowania z /proc/mounts: `/dev/sdb1 -> (punkt, fstype)`.
pub fn parse_mounts(text: &str) -> BTreeMap<String, (String, String)> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 3 && f[0].starts_with("/dev/") {
            map.insert(f[0].to_string(), (unescape_mount(f[1]), f[2].to_string()));
        }
    }
    map
}

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// Nazwy urządzeń blokowych pod urządzeniem USB: rekurencyjnie szuka
/// katalogów `block` (mass-storage: `1-2:1.0/host0/target.../block/sdb`
/// oraz partycje `block/sdb/sdb1`).
fn find_blocks(dir: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 9 {
        return;
    }
    for entry in sorted_entries(dir) {
        let name = entry
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name == "block" {
            for b in sorted_entries(&entry) {
                let bn = b
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if valid_block_name(&bn) {
                    out.push(bn.clone());
                    // partycje: block/sdb/sdb1 (plik `partition`)
                    for p in sorted_entries(&b) {
                        let pn = p
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        if valid_block_name(&pn) && p.join("partition").exists() {
                            out.push(pn);
                        }
                    }
                }
            }
        } else if entry.is_dir() {
            find_blocks(&entry, depth + 1, out);
        }
    }
}

/// Tylko nazwy, na których wolno w ogóle rozważać akcje.
pub fn valid_block_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 32
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return false;
    }
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if let Some(rest) = name.strip_prefix("sd") {
        // sdb, sdb1, sdaa12
        let letters = rest.chars().take_while(|c| c.is_ascii_lowercase()).count();
        return letters > 0 && (letters == rest.len() || digits(&rest[letters..]));
    }
    if let Some(rest) = name.strip_prefix("sr") {
        return digits(rest);
    }
    if let Some(rest) = name.strip_prefix("mmcblk") {
        // mmcblk0, mmcblk0p1
        return match rest.split_once('p') {
            Some((a, b)) => digits(a) && digits(b),
            None => digits(rest),
        };
    }
    if let Some(rest) = name.strip_prefix("nvme") {
        // nvme0n1, nvme0n1p2
        let Some((ctrl, ns)) = rest.split_once('n') else {
            return false;
        };
        return digits(ctrl)
            && match ns.split_once('p') {
                Some((a, b)) => digits(a) && digits(b),
                None => digits(ns),
            };
    }
    false
}

/// `sdb1` albo `/dev/sdb1` -> `sdb1`; wszystko inne odrzucane
/// (ścieżki, `..`, urządzenia wirtualne loop/dm/md/zram...).
pub fn normalize_block_input(input: &str) -> Result<String, String> {
    let name = input.strip_prefix("/dev/").unwrap_or(input);
    if name.contains('/') || name.contains("..") || !valid_block_name(name) {
        return Err(format!(
            "nieprawidłowe urządzenie blokowe: {input} (oczekiwano np. /dev/sdb1, /dev/mmcblk0p1)"
        ));
    }
    Ok(name.to_string())
}

/// Dysk nadrzędny partycji: sdb1->sdb, mmcblk0p1->mmcblk0, nvme0n1p1->nvme0n1.
pub fn parent_disk(name: &str) -> String {
    if let Some(i) = name.rfind('p') {
        if (name.starts_with("mmcblk") || name.starts_with("nvme"))
            && i > 0
            && name[i + 1..].chars().all(|c| c.is_ascii_digit())
            && !name[i + 1..].is_empty()
        {
            return name[..i].to_string();
        }
    }
    name.trim_end_matches(|c: char| c.is_ascii_digit())
        .to_string()
}

fn block_from_class(
    roots: &Roots,
    name: &str,
    mounts: &BTreeMap<String, (String, String)>,
) -> BlockDev {
    let dir = roots.block.join(name);
    let removable = read_trim(&dir.join("removable"))
        .map(|v| v == "1")
        .unwrap_or(false);
    let size_bytes = read_trim(&dir.join("size"))
        .and_then(|v| v.parse::<u64>().ok())
        .map(|sectors| sectors.saturating_mul(512));
    let path = format!("/dev/{name}");
    let (mountpoint, fstype) = match mounts.get(&path) {
        Some((m, f)) => (Some(m.clone()), Some(f.clone())),
        None => (None, None),
    };
    BlockDev {
        name: name.to_string(),
        path,
        removable,
        partition: dir.join("partition").exists(),
        size_bytes,
        mountpoint,
        fstype,
        usb_device: None,
    }
}

/// Pełny skan: urządzenia USB z sysfs + wszystkie urządzenia blokowe
/// z /sys/class/block (removable też spoza USB, np. czytnik kart).
pub fn scan(roots: &Roots) -> Snapshot {
    let mounts = std::fs::read_to_string(&roots.mounts)
        .map(|t| parse_mounts(&t))
        .unwrap_or_default();
    let usb_root_present = roots.usb.is_dir();
    let mut devices = Vec::new();
    let mut usb_block_owner: BTreeMap<String, String> = BTreeMap::new();

    if usb_root_present {
        for entry in sorted_entries(&roots.usb) {
            let name = entry
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // interfejsy (1-2:1.0) pomijamy na poziomie urządzeń
            if name.contains(':') {
                continue;
            }
            let (Some(vid), Some(pid)) = (
                read_trim(&entry.join("idVendor")),
                read_trim(&entry.join("idProduct")),
            ) else {
                continue;
            };
            let mut interfaces = Vec::new();
            for sub in sorted_entries(&entry) {
                let sn = sub
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !sn.contains(':') {
                    continue;
                }
                let driver = std::fs::read_link(sub.join("driver"))
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
                interfaces.push(Interface {
                    name: sn,
                    class: read_trim(&sub.join("bInterfaceClass")),
                    subclass: read_trim(&sub.join("bInterfaceSubClass")),
                    protocol: read_trim(&sub.join("bInterfaceProtocol")),
                    driver,
                });
            }
            let mut block_names = Vec::new();
            find_blocks(&entry, 0, &mut block_names);
            block_names.sort();
            block_names.dedup();
            for bn in &block_names {
                usb_block_owner.insert(bn.clone(), name.clone());
            }
            let mut dev = UsbDevice {
                name: name.clone(),
                vid: vid.to_lowercase(),
                pid: pid.to_lowercase(),
                manufacturer: read_trim(&entry.join("manufacturer")),
                product: read_trim(&entry.join("product")),
                serial: read_trim(&entry.join("serial")),
                device_class: read_trim(&entry.join("bDeviceClass")),
                speed_mbps: read_trim(&entry.join("speed")),
                bus: read_trim(&entry.join("busnum")).and_then(|v| v.parse().ok()),
                dev: read_trim(&entry.join("devnum")).and_then(|v| v.parse().ok()),
                version: read_trim(&entry.join("version")),
                max_power: read_trim(&entry.join("bMaxPower")),
                authorized: read_trim(&entry.join("authorized")).map(|v| v == "1"),
                interfaces,
                blocks: block_names
                    .iter()
                    .map(|bn| {
                        let mut b = block_from_class(roots, bn, &mounts);
                        b.usb_device = Some(name.clone());
                        b
                    })
                    .collect(),
                lsusb_name: None,
                tags: Vec::new(),
            };
            dev.tags = classify(&dev);
            devices.push(dev);
        }
    }

    let mut blocks = Vec::new();
    for entry in sorted_entries(&roots.block) {
        let name = entry
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !valid_block_name(&name) {
            continue;
        }
        let mut b = block_from_class(roots, &name, &mounts);
        if let Some(owner) = usb_block_owner.get(&name) {
            b.usb_device = Some(owner.clone());
        } else if let Ok(target) = std::fs::read_link(&entry) {
            // /sys/class/block/sdb -> ../../devices/.../usb1/1-2/.../block/sdb
            let t = target.to_string_lossy();
            if t.split('/').any(|seg| seg.starts_with("usb")) {
                b.usb_device = Some("usb".into());
            }
        }
        blocks.push(b);
    }
    // bloki spod USB, których nie ma w /sys/class/block (np. testy)
    for dev in &devices {
        for b in &dev.blocks {
            if !blocks.iter().any(|x| x.name == b.name) {
                blocks.push(b.clone());
            }
        }
    }
    blocks.sort_by(|a, b| a.name.cmp(&b.name));
    devices.sort_by(|a, b| (a.bus, a.dev, &a.name).cmp(&(b.bus, b.dev, &b.name)));
    Snapshot {
        devices,
        blocks,
        usb_root_present,
    }
}

/// Wyjście `lsusb`: `Bus 001 Device 002: ID 1234:5678 Nazwa`.
pub fn parse_lsusb(text: &str) -> Vec<(u32, u32, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        // Bus BBB Device DDD: ID vid:pid nazwa...
        if f.len() >= 6 && f[0] == "Bus" && f[2] == "Device" && f[4] == "ID" {
            if let (Ok(bus), Ok(dev)) = (
                f[1].parse::<u32>(),
                f[3].trim_end_matches(':').parse::<u32>(),
            ) {
                out.push((bus, dev, f[5].to_lowercase(), f[6..].join(" ")));
            }
        }
    }
    out
}

/// Dokleja nazwy z lsusb do urządzeń (po bus/dev, awaryjnie po VID:PID).
pub fn merge_lsusb(devices: &mut [UsbDevice], lsusb_text: &str) {
    for (bus, devnum, id, name) in parse_lsusb(lsusb_text) {
        if name.is_empty() {
            continue;
        }
        let idx = devices
            .iter()
            .position(|d| d.bus == Some(bus) && d.dev == Some(devnum))
            .or_else(|| {
                devices
                    .iter()
                    .position(|d| d.id() == id && d.lsusb_name.is_none())
            });
        if let Some(d) = idx.map(|i| &mut devices[i]) {
            d.lsusb_name = Some(name);
            d.tags = classify(d);
        }
    }
}

/// Znane identyfikatory trybów serwisowych / modemów (heurystyka,
/// nie pewnik: wynik zawsze oznaczony jako wykrycie, nie fakt).
const FASTBOOT_IDS: &[&str] = &["18d1:d00d", "18d1:4ee0", "22b8:2e80", "0fce:0dde"];
const HEIMDALL_IDS: &[&str] = &["04e8:685d", "04e8:68c3", "04e8:6610"];
const ADB_IDS: &[&str] = &["18d1:4ee7", "18d1:4ee2", "22b8:2e76", "04e8:6860"];
/// Modemy zgłaszające się najpierw jako pamięć masowa: (id, flaga usb_modeswitch).
pub const MODESWITCH_KNOWN: &[(&str, &str)] = &[
    ("12d1:1446", "-J"), // Huawei storage -> modem
    ("12d1:1505", "-J"),
    ("12d1:1f01", "-J"),
    ("19d2:2000", "-X"), // ZTE
    ("19d2:0157", "-X"),
    ("1bbb:f000", "-X"), // Alcatel
    ("05c6:1000", "-X"), // Qualcomm storage
    ("0fce:d0e1", "-K"), // Sony
    ("1199:0fff", "-G"), // Sierra
];

/// Klasyfikacja urządzenia po VID:PID, napisach i interfejsach.
/// Interfejs FF/42/01 = ADB, FF/42/03 = fastboot (standard Androida).
pub fn classify(dev: &UsbDevice) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    macro_rules! push {
        ($t:expr) => {
            if !tags.iter().any(|x| x == $t) {
                tags.push($t.to_string());
            }
        };
    }
    let id = dev.id();
    let text = format!(
        "{} {} {}",
        dev.manufacturer.as_deref().unwrap_or(""),
        dev.product.as_deref().unwrap_or(""),
        dev.lsusb_name.as_deref().unwrap_or("")
    )
    .to_lowercase();

    if FASTBOOT_IDS.contains(&id.as_str())
        || text.contains("fastboot")
        || text.contains("bootloader")
    {
        push!("android-fastboot");
    }
    if HEIMDALL_IDS.contains(&id.as_str())
        || text.contains("heimdall")
        || text.contains("download mode")
        || (dev.vid == "04e8" && text.contains("gadget serial"))
    {
        push!("heimdall-download");
    }
    if ADB_IDS.contains(&id.as_str()) || text.contains("adb interface") {
        push!("android-adb");
    }
    for iface in &dev.interfaces {
        let triple_owned = (
            iface.class.as_deref().unwrap_or("").to_lowercase(),
            iface.subclass.as_deref().unwrap_or("").to_lowercase(),
            iface.protocol.as_deref().unwrap_or("").to_lowercase(),
        );
        let triple = (
            triple_owned.0.as_str(),
            triple_owned.1.as_str(),
            triple_owned.2.as_str(),
        );
        match triple {
            ("ff", "42", "01") => push!("android-adb"),
            ("ff", "42", "03") => push!("android-fastboot"),
            ("08", _, _) => push!("mass-storage"),
            ("09", _, _) => push!("hub"),
            ("03", _, _) => push!("hid"),
            ("02", _, _) | ("0a", _, _) => push!("serial/modem"),
            ("e0", _, _) => push!("wireless"),
            _ => {}
        }
        if iface.driver.as_deref() == Some("usb-storage") || iface.driver.as_deref() == Some("uas")
        {
            push!("mass-storage");
        }
    }
    if dev.device_class.as_deref() == Some("09") {
        push!("hub");
    }
    if !dev.blocks.is_empty() {
        push!("mass-storage");
    }
    let modem_maker = ["huawei", "zte", "qualcomm", "sierra", "novatel", "alcatel"]
        .iter()
        .any(|m| text.contains(m));
    if MODESWITCH_KNOWN.iter().any(|(k, _)| *k == id)
        || (modem_maker && tags.iter().any(|t| t == "mass-storage"))
    {
        push!("modem-modeswitch-candidate");
    }
    if tags
        .iter()
        .any(|t| t.starts_with("android-") || t == "heimdall-download")
        || text.contains("android")
    {
        push!("android");
    }
    tags
}

/// Urządzenie po selektorze: nazwa sysfs (`1-2`), `vid:pid`,
/// `bus:dev` (np. `1:3`), numer seryjny albo `/dev/sdb1`.
pub fn find_device<'a>(devices: &'a [UsbDevice], selector: &str) -> Result<&'a UsbDevice, String> {
    let sel = selector.trim();
    let found: Vec<&UsbDevice> = devices
        .iter()
        .filter(|d| {
            d.name == sel
                || d.id().eq_ignore_ascii_case(sel)
                || d.serial.as_deref() == Some(sel)
                || match (d.bus, d.dev) {
                    (Some(b), Some(n)) => format!("{b}:{n}") == sel,
                    _ => false,
                }
                || d.blocks.iter().any(|b| b.path == sel || b.name == sel)
        })
        .collect();
    match found.len() {
        1 => Ok(found[0]),
        0 => Err(format!(
            "nie znaleziono urządzenia USB: {selector} (zlom-usb list)"
        )),
        n => Err(format!(
            "selektor {selector} pasuje do {n} urządzeń; podaj nazwę sysfs albo numer seryjny"
        )),
    }
}

pub fn find_block<'a>(blocks: &'a [BlockDev], input: &str) -> Result<&'a BlockDev, String> {
    let name = normalize_block_input(input)?;
    blocks
        .iter()
        .find(|b| b.name == name)
        .ok_or_else(|| format!("nie ma urządzenia blokowego /dev/{name} (zlom-usb block)"))
}

const CRITICAL_MOUNTS: &[&str] = &["/", "/boot", "/boot/efi", "/usr", "/etc", "/home", "/var"];

/// Wspólna bramka bezpieczeństwa akcji na nośniku.
fn guard_block(block: &BlockDev) -> Result<(), String> {
    if !block.removable && block.usb_device.is_none() {
        return Err(format!(
            "{} nie jest removable ani pod USB — odmawiam (chronię dyski systemowe)",
            block.path
        ));
    }
    if let Some(m) = &block.mountpoint {
        if CRITICAL_MOUNTS.contains(&m.as_str()) {
            return Err(format!(
                "{} jest zamontowane jako {m} — odmawiam",
                block.path
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub program: String,
    pub args: Vec<String>,
    pub description: String,
    pub device: String,
}

impl Planned {
    pub fn command_line(&self) -> String {
        format!("{} {}", self.program, self.args.join(" "))
    }
    pub fn to_value(&self) -> Value {
        Value::obj(vec![
            ("program", Value::s(&self.program)),
            ("args", Value::strs(&self.args)),
            ("command", Value::s(&self.command_line())),
            ("description", Value::s(&self.description)),
            ("device", Value::s(&self.device)),
        ])
    }
}

pub fn plan_mount(blocks: &[BlockDev], input: &str) -> Result<Planned, String> {
    let b = find_block(blocks, input)?;
    guard_block(b)?;
    if let Some(m) = &b.mountpoint {
        return Err(format!("{} już zamontowane w {m}", b.path));
    }
    Ok(Planned {
        program: "udisksctl".into(),
        args: vec!["mount".into(), "-b".into(), b.path.clone()],
        description: format!("montowanie {} przez udisksctl", b.path),
        device: b.path.clone(),
    })
}

pub fn plan_umount(blocks: &[BlockDev], input: &str) -> Result<Planned, String> {
    let b = find_block(blocks, input)?;
    guard_block(b)?;
    if b.mountpoint.is_none() {
        return Err(format!("{} nie jest zamontowane", b.path));
    }
    Ok(Planned {
        program: "udisksctl".into(),
        args: vec!["unmount".into(), "-b".into(), b.path.clone()],
        description: format!(
            "odmontowanie {} ({}) przez udisksctl",
            b.path,
            b.mountpoint.as_deref().unwrap_or("?")
        ),
        device: b.path.clone(),
    })
}

/// Eject = bezpieczne wyłączenie zasilania dysku (udisksctl power-off),
/// awaryjnie `eject`. Partycja jest sprowadzana do całego dysku.
pub fn plan_eject(blocks: &[BlockDev], input: &str, use_udisks: bool) -> Result<Planned, String> {
    let b = find_block(blocks, input)?;
    guard_block(b)?;
    let disk = parent_disk(&b.name);
    let mounted: Vec<&BlockDev> = blocks
        .iter()
        .filter(|x| parent_disk(&x.name) == disk && x.mountpoint.is_some())
        .collect();
    if let Some(m) = mounted.iter().find(|x| {
        x.mountpoint
            .as_deref()
            .map(|p| CRITICAL_MOUNTS.contains(&p))
            .unwrap_or(false)
    }) {
        return Err(format!(
            "{} jest zamontowane jako krytyczne — odmawiam eject",
            m.path
        ));
    }
    if !mounted.is_empty() {
        let list: Vec<String> = mounted
            .iter()
            .map(|x| format!("{} ({})", x.path, x.mountpoint.as_deref().unwrap_or("?")))
            .collect();
        return Err(format!(
            "najpierw odmontuj: {} (zlom-usb umount ...)",
            list.join(", ")
        ));
    }
    let disk_path = format!("/dev/{disk}");
    if use_udisks {
        Ok(Planned {
            program: "udisksctl".into(),
            args: vec!["power-off".into(), "-b".into(), disk_path.clone()],
            description: format!("eject/power-off {disk_path} przez udisksctl"),
            device: disk_path,
        })
    } else {
        Ok(Planned {
            program: "eject".into(),
            args: vec![disk_path.clone()],
            description: format!("eject {disk_path} (brak udisksctl)"),
            device: disk_path,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModeswitchOpts {
    pub message: Option<String>,
    pub config: Option<PathBuf>,
    pub eject: bool,
}

/// Plan usb_modeswitch: znane modemy dostają swoją flagę, reszta
/// wymaga jawnego `--message-content HEX`, `--config PLIK`
/// albo `--eject` — bez zgadywania komunikatu przełączającego.
pub fn plan_modeswitch(
    devices: &[UsbDevice],
    selector: &str,
    opts: &ModeswitchOpts,
) -> Result<Planned, String> {
    let dev = find_device(devices, selector)?;
    let mut args = vec![
        "-v".to_string(),
        format!("0x{}", dev.vid),
        "-p".to_string(),
        format!("0x{}", dev.pid),
    ];
    if let Some(msg) = &opts.message {
        let hex = msg.trim().trim_start_matches("0x");
        if hex.is_empty()
            || hex.len() % 2 != 0
            || hex.len() > 128
            || !hex.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err("--message-content musi być parzystym hexem (maks. 64 bajty)".into());
        }
        args.push("-M".into());
        args.push(hex.to_lowercase());
    } else if let Some(cfg) = &opts.config {
        if !cfg.is_file() {
            return Err(format!(
                "brak pliku konfiguracji modeswitch: {}",
                cfg.display()
            ));
        }
        args.push("-c".into());
        args.push(cfg.to_string_lossy().into_owned());
    } else if opts.eject {
        args.push("-X".into());
    } else if let Some((_, flag)) = MODESWITCH_KNOWN.iter().find(|(k, _)| *k == dev.id()) {
        args.push(flag.to_string());
    } else {
        return Err(format!(
            "{} ({}) nie jest znanym modemem modeswitch; podaj --message-content HEX, \
             --config PLIK albo --eject (standardowy komunikat eject)",
            dev.display_name(),
            dev.id()
        ));
    }
    Ok(Planned {
        program: "usb_modeswitch".into(),
        args,
        description: format!(
            "usb_modeswitch {} ({}) — zwykle wymaga roota; zlom-usb nie podnosi uprawnień sam",
            dev.display_name(),
            dev.id()
        ),
        device: dev.id(),
    })
}

pub const FORMAT_FS: &[&str] = &["ext4", "vfat", "exfat", "ntfs"];

fn valid_label(fs: &str, label: &str) -> Result<(), String> {
    let max = match fs {
        "vfat" => 11,
        "exfat" => 15,
        "ext4" => 16,
        _ => 32,
    };
    if label.is_empty()
        || label.chars().count() > max
        || !label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "etykieta dla {fs}: 1-{max} znaków [A-Za-z0-9_-], dostałem: {label}"
        ));
    }
    Ok(())
}

/// Format — najostrzejsza bramka: nośnik removable/USB, odmontowany,
/// `--confirm-device` zgodne co do znaku z `/dev/...`. CLI dokłada
/// jeszcze wpisanie `FORMAT /dev/...` ręcznie. Bez tego ani rusz.
pub fn plan_format(
    blocks: &[BlockDev],
    input: &str,
    fs: &str,
    label: Option<&str>,
    confirm_device: Option<&str>,
) -> Result<Planned, String> {
    let b = find_block(blocks, input)?;
    guard_block(b)?;
    if !FORMAT_FS.contains(&fs) {
        return Err(format!(
            "system plików {fs} spoza listy: {}",
            FORMAT_FS.join(", ")
        ));
    }
    match confirm_device {
        None => {
            return Err(format!(
                "format wymaga --confirm-device {} (dokładnie ta ścieżka)",
                b.path
            ))
        }
        Some(c) if c != b.path => {
            return Err(format!(
                "--confirm-device {c} nie zgadza się z urządzeniem {} — odmawiam",
                b.path
            ))
        }
        _ => {}
    }
    if let Some(m) = &b.mountpoint {
        return Err(format!(
            "{} jest zamontowane w {m}; najpierw zlom-usb umount {}",
            b.path, b.path
        ));
    }
    if let Some(l) = label {
        valid_label(fs, l)?;
    }
    let (program, mut args): (&str, Vec<String>) = match fs {
        "ext4" => (
            "mkfs.ext4",
            label
                .map(|l| vec!["-L".into(), l.to_string()])
                .unwrap_or_default(),
        ),
        "vfat" => {
            let mut a = vec!["-F".into(), "32".into()];
            if let Some(l) = label {
                a.push("-n".into());
                a.push(l.to_uppercase());
            }
            ("mkfs.vfat", a)
        }
        "exfat" => (
            "mkfs.exfat",
            label
                .map(|l| vec!["-n".into(), l.to_string()])
                .unwrap_or_default(),
        ),
        _ => {
            let mut a = vec!["-Q".into()];
            if let Some(l) = label {
                a.push("-L".into());
                a.push(l.to_string());
            }
            ("mkfs.ntfs", a)
        }
    };
    args.push(b.path.clone());
    Ok(Planned {
        program: program.into(),
        args,
        description: format!(
            "FORMAT {} jako {fs} — WSZYSTKIE DANE NA {} ZOSTANĄ USUNIĘTE",
            b.path, b.path
        ),
        device: b.path.clone(),
    })
}

/// Narzędzia zewnętrzne, których obecność raportujemy (wykrywanie,
/// nie instalacja): lsusb/udisksctl/usb_modeswitch/adb/fastboot/
/// heimdall/eject/lsblk.
pub const TOOLS: &[&str] = &[
    "lsusb",
    "udisksctl",
    "usb_modeswitch",
    "adb",
    "fastboot",
    "heimdall",
    "eject",
    "lsblk",
];

pub fn which(name: &str, path_var: &str) -> Option<PathBuf> {
    for dir in path_var.split(':').filter(|d| !d.is_empty()) {
        let cand = Path::new(dir).join(name);
        if is_executable(&cand) {
            return Some(cand);
        }
    }
    None
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

pub fn tools_status(path_var: &str) -> Vec<(String, Option<PathBuf>)> {
    TOOLS
        .iter()
        .map(|t| (t.to_string(), which(t, path_var)))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct CmdOut {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Uruchamia komendę z limitem czasu (30 s) i wyjścia (1 MiB/strumień),
/// bez shella — argumenty nigdy nie są interpretowane.
pub fn run_capped(program: &str, args: &[String], timeout: Duration) -> Result<CmdOut, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program}: {e} (czy narzędzie jest zainstalowane?)"))?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_t = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.take(1024 * 1024 + 1).read_to_end(&mut buf);
        }
        buf
    });
    let err_t = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.take(1024 * 1024 + 1).read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{program}: przekroczony limit czasu {} s",
                    timeout.as_secs()
                ));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    if stdout.len() > 1024 * 1024 || stderr.len() > 1024 * 1024 {
        return Err(format!("{program}: wyjście przekracza limit 1 MiB"));
    }
    Ok(CmdOut {
        success: status.success(),
        code: status.code(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str, removable: bool, usb: bool, mount: Option<&str>) -> BlockDev {
        BlockDev {
            name: name.into(),
            path: format!("/dev/{name}"),
            removable,
            partition: name
                .chars()
                .last()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false),
            size_bytes: Some(8_000_000_000),
            mountpoint: mount.map(|s| s.to_string()),
            fstype: mount.map(|_| "vfat".to_string()),
            usb_device: if usb { Some("1-2".into()) } else { None },
        }
    }

    #[test]
    fn lsusb_parse_and_mounts() {
        let v = parse_lsusb("Bus 001 Device 003: ID 18d1:d00d Google Inc. Nexus\nśmieć\n");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].2, "18d1:d00d");
        let m = parse_mounts("/dev/sdb1 /media/My\\040Disk vfat rw 0 0\nproc /proc proc rw 0 0\n");
        assert_eq!(m["/dev/sdb1"].0, "/media/My Disk");
    }

    #[test]
    fn block_name_safety() {
        assert_eq!(normalize_block_input("/dev/sdb1").unwrap(), "sdb1");
        assert_eq!(normalize_block_input("mmcblk0p1").unwrap(), "mmcblk0p1");
        for bad in [
            "/dev/sda; rm -rf /",
            "../sdb1",
            "/dev/loop0",
            "/dev/dm-0",
            "sdb/1",
            "",
        ] {
            assert!(normalize_block_input(bad).is_err(), "{bad}");
        }
        assert_eq!(parent_disk("sdb1"), "sdb");
        assert_eq!(parent_disk("mmcblk0p1"), "mmcblk0");
        assert_eq!(parent_disk("nvme0n1p2"), "nvme0n1");
    }

    #[test]
    fn mount_umount_eject_guards() {
        let blocks = vec![
            block("sda1", false, false, Some("/")),
            block("sdb1", true, true, None),
            block("sdc1", true, true, Some("/media/usb")),
        ];
        assert!(plan_mount(&blocks, "/dev/sda1").is_err()); // systemowy
        assert_eq!(
            plan_mount(&blocks, "sdb1").unwrap().command_line(),
            "udisksctl mount -b /dev/sdb1"
        );
        assert!(plan_mount(&blocks, "sdc1").is_err()); // już zamontowane
        assert!(plan_umount(&blocks, "sdb1").is_err()); // nie zamontowane
        assert_eq!(
            plan_umount(&blocks, "sdc1").unwrap().args,
            vec!["unmount", "-b", "/dev/sdc1"]
        );
        assert!(plan_eject(&blocks, "sdc1", true).is_err()); // najpierw umount
        assert_eq!(
            plan_eject(&blocks, "sdb1", true).unwrap().command_line(),
            "udisksctl power-off -b /dev/sdb"
        );
        assert_eq!(plan_eject(&blocks, "sdb1", false).unwrap().program, "eject");
    }

    #[test]
    fn format_needs_exact_confirm() {
        let blocks = vec![
            block("sdb1", true, true, None),
            block("sdc1", true, true, Some("/media/x")),
        ];
        assert!(plan_format(&blocks, "sdb1", "vfat", None, None).is_err());
        assert!(plan_format(&blocks, "sdb1", "vfat", None, Some("/dev/sdc1")).is_err());
        assert!(plan_format(&blocks, "sdb1", "vfat", None, Some("sdb1")).is_err());
        assert!(plan_format(&blocks, "sdc1", "vfat", None, Some("/dev/sdc1")).is_err()); // mounted
        assert!(plan_format(&blocks, "sdb1", "btrfs", None, Some("/dev/sdb1")).is_err());
        let p = plan_format(&blocks, "sdb1", "vfat", Some("pendrive"), Some("/dev/sdb1")).unwrap();
        assert_eq!(p.command_line(), "mkfs.vfat -F 32 -n PENDRIVE /dev/sdb1");
    }

    #[test]
    fn classify_android_heimdall_modem() {
        let mut d = UsbDevice {
            name: "1-2".into(),
            vid: "18d1".into(),
            pid: "d00d".into(),
            product: Some("Android Bootloader Interface".into()),
            interfaces: vec![Interface {
                name: "1-2:1.0".into(),
                class: Some("ff".into()),
                subclass: Some("42".into()),
                protocol: Some("03".into()),
                driver: None,
            }],
            ..Default::default()
        };
        let tags = classify(&d);
        assert!(tags.contains(&"android-fastboot".to_string()), "{tags:?}");
        d.vid = "04e8".into();
        d.pid = "685d".into();
        d.product = Some("Gadget Serial".into());
        d.interfaces.clear();
        assert!(classify(&d).contains(&"heimdall-download".to_string()));
        d.vid = "12d1".into();
        d.pid = "1446".into();
        d.product = Some("HUAWEI Mobile".into());
        let tags = classify(&d);
        assert!(tags.contains(&"modem-modeswitch-candidate".to_string()));
        let plan = plan_modeswitch(&[d.clone()], "12d1:1446", &ModeswitchOpts::default()).unwrap();
        assert_eq!(plan.command_line(), "usb_modeswitch -v 0x12d1 -p 0x1446 -J");
        // nieznany modem bez jawnego komunikatu: odmowa
        d.pid = "9999".into();
        assert!(plan_modeswitch(&[d], "1-2", &ModeswitchOpts::default()).is_err());
    }
}
