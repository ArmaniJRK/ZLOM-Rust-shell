//! Meth w aplikacji audytującej zlom-ai: defensywna analiza
//! metadata binarek ELF/PE/APK — nagłówki, sekcje z entropią,
//! importy, stringi (tylko liczone), hardening ELF.
//!
//! Granica jak w module meth RDZY: tylko metadata i heurystyki,
//! BEZ sygnatur payloadów i bez wykrywania malware. Ustalenia
//! (wysoka entropia, .symtab, brak PIE/NX/RELRO) to wskazówki,
//! nie dowód. Tylko odczyt, zero sieci.
//!
//! Droga analizy: preferowane `rdza meth analyze --json`
//! (env ZLOM_AI_RDZA, PATH/cache, target repo), bez RDZY
//! wbudowany parser. Raport mówi, której drogi użyto.
//!
//! Kody wyjścia: OK=0, WARN=1, ERROR=2, SKIP=3.

use crate::config::Lang;
use crate::learning;
use crate::ollama::json_escape;
use crate::tester::{self, CmdSpec};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Warn,
    Error,
    Skip,
}

impl Verdict {
    pub fn code(self) -> &'static str {
        match self {
            Verdict::Ok => "OK",
            Verdict::Warn => "WARN",
            Verdict::Error => "ERROR",
            Verdict::Skip => "SKIP",
        }
    }
    pub fn exit_code(self) -> i32 {
        match self {
            Verdict::Ok => 0,
            Verdict::Warn => 1,
            Verdict::Error => 2,
            Verdict::Skip => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    pub size: u64,
    pub entropy: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub warn: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileReport {
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub sha256: String,
    pub entropy: f64,
    pub sections: Vec<Section>,
    pub imports: Vec<String>,
    pub strings: usize,
    pub source: String,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MethReport {
    pub verdict: Verdict,
    pub files: Vec<FileReport>,
    pub warnings: Vec<String>,
    pub infos: Vec<String>,
    pub duration_ms: u128,
    pub message: Option<String>,
}

const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
const ENTROPY_WARN: f64 = 7.2;

const ECOSYSTEM_BINARIES: &[&str] = &[
    "zlom",
    "rdza",
    "cola",
    "mouldc",
    "translate",
    "swapsrv",
    "cx80",
    "zlom-edit",
    "zlom-proc",
    "zlom-db",
    "zlom-dev",
    "zlom-ai",
    "zlom-usb",
];

const DECLARED_NETWORK: &[&str] = &["swapsrv", "rdza", "cola", "zlom", "zlom-usb"];

const NETWORK_LIBS: &[&str] = &[
    "libssl",
    "libcrypto",
    "libcurl",
    "libssh",
    "libsodium",
    "libgnutls",
    "libnss",
    "libmbedtls",
    "ws2_32",
    "winhttp",
    "wininet",
    "libpcap",
];

pub fn find_rdza(root: Option<&Path>) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("ZLOM_AI_RDZA") {
        let path = PathBuf::from(path);
        return if path.is_file() { Some(path) } else { None };
    }
    if let Some(found) = tester::find_program("rdza") {
        return Some(found);
    }
    if let Some(root) = root {
        let candidate = root.join("Programs/rdza/target/release/rdza");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn entropy(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for byte in data {
        counts[*byte as usize] += 1;
    }
    let len = data.len() as f64;
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = *c as f64 / len;
            -p * p.log2()
        })
        .sum()
}

fn u16le(d: &[u8], o: usize) -> u16 {
    d.get(o..o + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .unwrap_or(0)
}
fn u32le(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .unwrap_or(0)
}
fn u64le(d: &[u8], o: usize) -> u64 {
    d.get(o..o + 8)
        .map(|s| u64::from_le_bytes(s.try_into().unwrap_or([0; 8])))
        .unwrap_or(0)
}

fn detect_kind(data: &[u8], path: &Path) -> String {
    if data.starts_with(b"\x7fELF") {
        "ELF".into()
    } else if data.starts_with(b"MZ")
        && data
            .get(u32le(data, 0x3c) as usize..)
            .map(|s| s.starts_with(b"PE\0\0"))
            .unwrap_or(false)
    {
        "PE".into()
    } else if data.starts_with(b"PK\x03\x04") {
        if path.extension().map(|e| e == "apk").unwrap_or(false) {
            "APK".into()
        } else {
            "ZIP".into()
        }
    } else {
        "nieznany".into()
    }
}

fn elf_sections(d: &[u8]) -> Vec<Section> {
    let mut out = Vec::new();
    if !d.starts_with(b"\x7fELF") || d.len() < 64 {
        return out;
    }
    let is64 = d[4] == 2;
    let (shoff, shentsize, shnum, shstrndx) = if is64 {
        (
            u64le(d, 0x28) as usize,
            u16le(d, 0x3a) as usize,
            u16le(d, 0x3c) as usize,
            u16le(d, 0x3e) as usize,
        )
    } else {
        (
            u32le(d, 0x20) as usize,
            u16le(d, 0x2e) as usize,
            u16le(d, 0x30) as usize,
            u16le(d, 0x32) as usize,
        )
    };
    if shoff == 0 || shentsize == 0 {
        return out;
    }
    let shstr_off = if shstrndx < shnum {
        let base = shoff + shstrndx * shentsize;
        if is64 {
            u64le(d, base + 0x18) as usize
        } else {
            u32le(d, base + 0x10) as usize
        }
    } else {
        0
    };
    for i in 0..shnum.min(256) {
        let base = shoff + i * shentsize;
        if base + shentsize > d.len() {
            break;
        }
        let name_off = u32le(d, base) as usize;
        let (off, size) = if is64 {
            (u64le(d, base + 0x18) as usize, u64le(d, base + 0x20))
        } else {
            (u32le(d, base + 0x10) as usize, u32le(d, base + 0x14) as u64)
        };
        let name = if shstr_off > 0 {
            let start = (shstr_off + name_off).min(d.len());
            let end = d[start..]
                .iter()
                .position(|b| *b == 0)
                .map(|p| start + p)
                .unwrap_or(d.len());
            String::from_utf8_lossy(&d[start..end]).into_owned()
        } else {
            format!("section{i}")
        };
        let bytes = d.get(off..off.saturating_add(size as usize)).unwrap_or(&[]);
        out.push(Section {
            name,
            size,
            entropy: entropy(bytes),
        });
    }
    out
}

fn pe_sections(d: &[u8]) -> Vec<Section> {
    let mut out = Vec::new();
    if !d.starts_with(b"MZ") || d.len() < 0x40 {
        return out;
    }
    let pe = u32le(d, 0x3c) as usize;
    if d.get(pe..pe + 4) != Some(b"PE\0\0") {
        return out;
    }
    let nsec = u16le(d, pe + 6) as usize;
    let opt_size = u16le(d, pe + 20) as usize;
    let table = pe + 24 + opt_size;
    for i in 0..nsec.min(96) {
        let base = table + i * 40;
        if base + 40 > d.len() {
            break;
        }
        let name = String::from_utf8_lossy(&d[base..base + 8])
            .trim_end_matches('\0')
            .to_string();
        let raw_size = u32le(d, base + 16) as u64;
        let raw_off = u32le(d, base + 20) as usize;
        let bytes = d
            .get(raw_off..raw_off.saturating_add(raw_size as usize))
            .unwrap_or(&[]);
        out.push(Section {
            name,
            size: raw_size,
            entropy: entropy(bytes),
        });
    }
    out
}

fn zip_entries(d: &[u8]) -> Vec<Section> {
    let mut out = Vec::new();
    if !d.starts_with(b"PK\x03\x04") {
        return out;
    }
    let mut i = 0;
    while i + 46 <= d.len() && out.len() < 500 {
        if &d[i..i + 4] == b"PK\x01\x02" {
            let comp = u32le(d, i + 20) as u64;
            let name_len = u16le(d, i + 28) as usize;
            let name = d
                .get(i + 46..i + 46 + name_len)
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .unwrap_or_default();
            out.push(Section {
                name,
                size: comp,
                entropy: 0.0,
            });
            i += 46 + name_len + u16le(d, i + 30) as usize + u16le(d, i + 32) as usize;
        } else {
            i += 1;
        }
    }
    out
}

fn strings_count(d: &[u8]) -> usize {
    let mut count = 0;
    let mut run = 0;
    for byte in d {
        if (0x20..0x7f).contains(byte) {
            run += 1;
        } else {
            if run >= 6 {
                count += 1;
            }
            run = 0;
        }
    }
    if run >= 6 {
        count += 1;
    }
    count
}

fn imports_builtin(d: &[u8], kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let marker: &[u8] = match kind {
        "ELF" => b".so",
        "PE" => b".dll",
        _ => return out,
    };
    let mut run: Vec<u8> = Vec::new();
    for byte in d.iter().chain(std::iter::once(&0u8)) {
        if (0x21..0x7f).contains(byte) {
            run.push(*byte);
        } else {
            if run.len() >= 6
                && run
                    .windows(marker.len())
                    .any(|w| w.eq_ignore_ascii_case(marker))
            {
                let s = String::from_utf8_lossy(&run).into_owned();
                let name = s.rsplit('/').next().unwrap_or(&s).to_string();
                if !out.contains(&name) {
                    out.push(name);
                }
            }
            run.clear();
        }
    }
    out.truncate(64);
    out
}

fn elf_hardening(d: &[u8]) -> Option<(bool, bool, bool)> {
    if !d.starts_with(b"\x7fELF") || d.len() < 64 {
        return None;
    }
    let is64 = d[4] == 2;
    let pie = u16le(d, 16) == 3;
    let (phoff, phentsize, phnum) = if is64 {
        (
            u64le(d, 0x20) as usize,
            u16le(d, 0x36) as usize,
            u16le(d, 0x38) as usize,
        )
    } else {
        (
            u32le(d, 0x1c) as usize,
            u16le(d, 0x2a) as usize,
            u16le(d, 0x2c) as usize,
        )
    };
    let mut nx = true;
    let mut relro = false;
    if phoff > 0 && phentsize > 0 {
        for i in 0..phnum.min(128) {
            let base = phoff + i * phentsize;
            if base + phentsize > d.len() {
                break;
            }
            let p_type = u32le(d, base);
            let p_flags = if is64 {
                u32le(d, base + 4)
            } else {
                u32le(d, base + 24)
            };
            match p_type {
                0x6474_e551 => {
                    if p_flags & 1 != 0 {
                        nx = false;
                    }
                }
                0x6474_e552 => relro = true,
                _ => {}
            }
        }
    }
    Some((pie, nx, relro))
}

pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(value);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

fn json_string_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":\"");
    let start = json.find(&needle)? + needle.len();
    let end = json[start..].find('"')? + start;
    Some(&json[start..end])
}

fn json_number_field(json: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\":");
    let start = json.find(&needle)? + needle.len();
    let rest = &json[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

pub fn parse_rdza_json(json: &str) -> Option<(String, String, Vec<Section>, Vec<String>)> {
    let sha = json_string_field(json, "sha256")?.to_string();
    let kind = json_string_field(json, "type")
        .unwrap_or("nieznany")
        .to_string();
    let mut sections = Vec::new();
    if let Some(start) = json.find("\"sections\":[") {
        let tail = &json[start..];
        for chunk in tail.split("{\"name\":\"").skip(1) {
            let Some(name_end) = chunk.find('"') else {
                continue;
            };
            sections.push(Section {
                name: chunk[..name_end].to_string(),
                size: json_number_field(chunk, "size").unwrap_or(0.0) as u64,
                entropy: json_number_field(chunk, "entropy").unwrap_or(0.0),
            });
            if sections.len() >= 256 {
                break;
            }
        }
    }
    let mut imports = Vec::new();
    if let Some(start) = json.find("\"imports\":[") {
        let tail = &json[start + 11..];
        if let Some(end) = tail.find(']') {
            for part in tail[..end].split(',') {
                let name = part.trim().trim_matches('"');
                if !name.is_empty() {
                    imports.push(name.to_string());
                }
            }
        }
    }
    Some((sha, kind, sections, imports))
}

fn run_rdza_meth(rdza: &Path, file: &Path) -> Option<(String, String, Vec<Section>, Vec<String>)> {
    let spec = CmdSpec {
        program: rdza.to_string_lossy().into_owned(),
        args: vec![
            "meth".into(),
            "analyze".into(),
            file.to_string_lossy().into_owned(),
            "--json".into(),
        ],
        cwd: file.parent().unwrap_or(Path::new(".")).to_path_buf(),
        envs: tester::offline_envs(),
    };
    let out = tester::run_spec_timeout(&spec, Duration::from_secs(120)).ok()?;
    if !out.success {
        return None;
    }
    parse_rdza_json(&out.stdout)
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    if let Ok(home) = std::env::var("HOME") {
        if let Some(rest) = text.strip_prefix(&home) {
            return format!("~{rest}");
        }
    }
    text
}

fn findings_for(
    path: &Path,
    kind: &str,
    sections: &[Section],
    imports: &[String],
    data: &[u8],
    pl: bool,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for section in sections {
        if section.size >= 1024 && section.entropy > ENTROPY_WARN {
            out.push(Finding {
                warn: true,
                text: if pl {
                    format!(
                        "{name}: sekcja {} entropia {:.2} > {ENTROPY_WARN} (możliwe pakowanie/szyfrowanie)",
                        section.name, section.entropy
                    )
                } else {
                    format!(
                        "{name}: section {} entropy {:.2} > {ENTROPY_WARN} (possibly packed/encrypted)",
                        section.name, section.entropy
                    )
                },
            });
        }
        if section.name == ".symtab" || section.name == ".strtab" {
            out.push(Finding {
                warn: true,
                text: if pl {
                    format!(
                        "{name}: {} {} B — nazwy symboli w binarce (strip na release)",
                        section.name, section.size
                    )
                } else {
                    format!(
                        "{name}: {} {} B — symbol names in the binary (strip for release)",
                        section.name, section.size
                    )
                },
            });
        }
    }
    if kind == "ELF" {
        if let Some((pie, nx, relro)) = elf_hardening(data) {
            if !pie {
                out.push(Finding {
                    warn: true,
                    text: format!("{name}: brak PIE (ET_EXEC zamiast ET_DYN)"),
                });
            }
            if !nx {
                out.push(Finding {
                    warn: true,
                    text: format!("{name}: brak NX (wykonywalny stos GNU_STACK)"),
                });
            }
            if !relro {
                out.push(Finding {
                    warn: true,
                    text: format!("{name}: brak RELRO (PT_GNU_RELRO)"),
                });
            }
        }
    }
    let declared = DECLARED_NETWORK.contains(&name.as_str());
    for import in imports {
        let lower = import.to_lowercase();
        if NETWORK_LIBS.iter().any(|lib| lower.contains(lib)) {
            out.push(Finding {
                warn: !declared,
                text: if pl {
                    format!(
                        "{name}: import sieciowy/krypto {import}{}",
                        if declared {
                            " (deklarowany w capabilities)"
                        } else {
                            " (niedeklarowany w capabilities)"
                        }
                    )
                } else {
                    format!(
                        "{name}: network/crypto import {import}{}",
                        if declared {
                            " (declared in capabilities)"
                        } else {
                            " (not declared in capabilities)"
                        }
                    )
                },
            });
        }
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mismatch = match kind {
        "ELF" => matches!(ext.as_str(), "exe" | "dll" | "apk" | "txt" | "png" | "jpg"),
        "PE" => matches!(ext.as_str(), "so" | "elf" | "apk" | "txt" | "png" | "jpg"),
        "APK" | "ZIP" => matches!(ext.as_str(), "exe" | "dll" | "so" | "elf"),
        _ => false,
    };
    if mismatch {
        out.push(Finding {
            warn: true,
            text: if pl {
                format!("{name}: rozszerzenie .{ext} niezgodne z typem {kind}")
            } else {
                format!("{name}: extension .{ext} does not match type {kind}")
            },
        });
    }
    out
}

fn analyze_file(path: &Path, rdza: Option<&Path>, pl: bool) -> Result<FileReport, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{}: symlink — pomijam", display_path(path)));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "{}: {} B ponad limit 256 MiB",
            display_path(path),
            meta.len()
        ));
    }
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let kind = detect_kind(&data, path);
    let (sha, sections, imports, source) = match rdza.and_then(|r| run_rdza_meth(r, path)) {
        Some((sha, _rdza_kind, sections, imports)) => (sha, sections, imports, "rdza meth"),
        None => {
            let sections = match kind.as_str() {
                "ELF" => elf_sections(&data),
                "PE" => pe_sections(&data),
                "APK" | "ZIP" => zip_entries(&data),
                _ => Vec::new(),
            };
            (
                sha256_hex(&data),
                sections,
                imports_builtin(&data, &kind),
                "wbudowany parser",
            )
        }
    };
    let findings = findings_for(path, &kind, &sections, &imports, &data, pl);
    Ok(FileReport {
        path: display_path(path),
        kind,
        size: data.len() as u64,
        sha256: sha,
        entropy: entropy(&data),
        sections,
        imports,
        strings: strings_count(&data),
        source: source.into(),
        findings,
    })
}

fn collect_dir(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 8 || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let name = entry.file_name();
            if name != "target" && name != ".git" {
                collect_dir(&path, out, depth + 1);
            }
        } else if meta.is_file() && meta.len() <= MAX_FILE_BYTES {
            if let Ok(mut file) = std::fs::File::open(&path) {
                use std::io::Read;
                let mut magic = [0u8; 4];
                if file.read_exact(&mut magic).is_ok()
                    && (magic.starts_with(b"\x7fELF")
                        || magic.starts_with(b"MZ")
                        || magic.starts_with(b"PK\x03\x04"))
                {
                    out.push(path);
                }
            }
        }
    }
}

fn ecosystem_binaries(root: Option<&Path>) -> Vec<PathBuf> {
    // Świadome wyłączenie odkrywania binarek (testy, consent):
    // ZLOM_AI_METH_BINARIES=none -> moduł SKIP bez ścieżki.
    if std::env::var("ZLOM_AI_METH_BINARIES").as_deref() == Ok("none") {
        return Vec::new();
    }
    let index_names = crate::swapsrv_autostart::fetch_index_program_names();
    let mut out: Vec<PathBuf> = Vec::new();
    for name in ECOSYSTEM_BINARIES {
        if let Some(names) = &index_names {
            let in_index = names.iter().any(|n| {
                n == name
                    || (*name == "rdza" && n == "rdza-cola")
                    || (*name == "cola" && n == "rdza-cola")
                    || (*name == "mouldc" && n == "mould")
                    || (*name == "translate" && n == "translations")
            });
            if !in_index && names.len() >= 4 {
                continue;
            }
        }
        let mut candidates = Vec::new();
        if let Some(found) = tester::find_program(name) {
            candidates.push(found);
        }
        if let Some(root) = root {
            for dir in [
                "Programs/zlom",
                "Programs/rdza",
                "Programs/mould",
                "Translations",
                "Programs/swapsrv",
                "Programs/cx80",
                "Programs/zlom-edit",
                "Programs/zlom-proc",
                "Programs/zlom-db",
                "Programs/zlom-dev",
                "Programs/zlom-ai",
                "Programs/zlom-usb",
            ] {
                candidates.push(root.join(dir).join("target/release").join(name));
            }
        }
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            if !out.contains(&found) {
                out.push(found);
            }
        }
    }
    out
}

fn load_hashes(home: &Path) -> BTreeMap<String, String> {
    let path = home.join("tests/meth-hashes.rdza");
    let mut map = BTreeMap::new();
    if let Ok(text) = std::fs::read_to_string(&path) {
        for line in text.lines() {
            if let Some((name, sha)) = line.split_once('\t') {
                map.insert(name.to_string(), sha.to_string());
            }
        }
    }
    map
}

fn save_hashes(home: &Path, map: &BTreeMap<String, String>) {
    let dir = home.join("tests");
    if learning::ensure_private_dir(&dir).is_ok() {
        let text: String = map
            .iter()
            .map(|(name, sha)| format!("{name}\t{sha}\n"))
            .collect();
        let _ = learning::write_private(&dir.join("meth-hashes.rdza"), &text);
    }
}

pub fn analyze(
    target: Option<&Path>,
    root: Option<&Path>,
    home: Option<&Path>,
    lang: Lang,
) -> MethReport {
    let started = Instant::now();
    let pl = lang == Lang::Pl;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut message = None;
    match target {
        Some(path) if path.is_file() => paths.push(path.to_path_buf()),
        Some(path) if path.is_dir() => collect_dir(path, &mut paths, 0),
        Some(path) => {
            message = Some(if pl {
                format!("{}: nie ma takiego pliku/katalogu", display_path(path))
            } else {
                format!("{}: no such file/directory", display_path(path))
            });
        }
        None => paths = ecosystem_binaries(root),
    }
    if paths.is_empty() {
        let report = MethReport {
            verdict: if message.is_some() {
                Verdict::Error
            } else {
                Verdict::Skip
            },
            files: Vec::new(),
            warnings: Vec::new(),
            infos: Vec::new(),
            duration_ms: started.elapsed().as_millis(),
            message: Some(message.unwrap_or_else(|| {
                if pl {
                    "meth: nie znaleziono binarek ekosystemu (PATH/cache/target) — SKIP".into()
                } else {
                    "meth: no ecosystem binaries found (PATH/cache/target) — SKIP".into()
                }
            })),
        };
        finish(&report, home);
        return report;
    }
    let rdza = find_rdza(root);
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    let mut infos = Vec::new();
    let previous = home.map(load_hashes).unwrap_or_default();
    let mut current = previous.clone();
    for path in &paths {
        match analyze_file(path, rdza.as_deref(), pl) {
            Ok(mut file) => {
                if let Some(old) = previous.get(&file.path) {
                    if *old != file.sha256 {
                        file.findings.push(Finding {
                            warn: false,
                            text: if pl {
                                format!(
                                    "{}: SHA-256 zmienił się od poprzedniego audytu ({}… -> {}…)",
                                    file.path,
                                    &old[..old.len().min(12)],
                                    &file.sha256[..file.sha256.len().min(12)]
                                )
                            } else {
                                format!(
                                    "{}: SHA-256 changed since the previous audit ({}… -> {}…)",
                                    file.path,
                                    &old[..old.len().min(12)],
                                    &file.sha256[..file.sha256.len().min(12)]
                                )
                            },
                        });
                    }
                }
                current.insert(file.path.clone(), file.sha256.clone());
                for finding in &file.findings {
                    if finding.warn {
                        warnings.push(finding.text.clone());
                    } else {
                        infos.push(finding.text.clone());
                    }
                }
                files.push(file);
            }
            Err(e) => warnings.push(e),
        }
    }
    if let Some(home) = home {
        save_hashes(home, &current);
    }
    let verdict = if files.is_empty() {
        Verdict::Error
    } else if warnings.is_empty() {
        Verdict::Ok
    } else {
        Verdict::Warn
    };
    let report = MethReport {
        verdict,
        files,
        warnings,
        infos,
        duration_ms: started.elapsed().as_millis(),
        message,
    };
    finish(&report, home);
    report
}

fn finish(report: &MethReport, home: Option<&Path>) {
    let Some(home) = home else { return };
    let _ = save_report(home, report);
    if report.verdict != Verdict::Skip {
        let _ = learning::record_episode(
            home,
            "meth",
            &format!(
                "meth files={} warnings={} infos={}",
                report.files.len(),
                report.warnings.len(),
                report.infos.len()
            ),
            "meth:analyze",
            report.verdict == Verdict::Ok,
            "meth",
        );
    }
}

pub fn save_report(home: &Path, report: &MethReport) -> Result<PathBuf, String> {
    let dir = home.join("tests");
    learning::ensure_private_dir(&dir)?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("meth-report-{ts}-{}.rdza", std::process::id()));
    let text = format!(
        "# zlom-ai meth report {ts}\n{}\n",
        format_report(report, Lang::Pl)
    );
    learning::write_private(&path, &learning::redact_secrets(&text))?;
    learning::write_private(
        &dir.join("last.rdza"),
        &format!("{}\n", path.to_string_lossy()),
    )?;
    Ok(path)
}

pub fn format_report(report: &MethReport, lang: Lang) -> String {
    let pl = lang == Lang::Pl;
    let mut lines = vec![format!(
        "[{}] meth: {} {} {:.1} s",
        report.verdict.code(),
        report.files.len(),
        if pl { "binarek" } else { "binaries" },
        report.duration_ms as f64 / 1000.0
    )];
    for file in &report.files {
        lines.push(format!(
            "    {} {} {} B entropia {:.2} sekcji {} importów {} stringów {} ({}) sha256 {}…",
            file.path,
            file.kind,
            file.size,
            file.entropy,
            file.sections.len(),
            file.imports.len(),
            file.strings,
            file.source,
            &file.sha256[..file.sha256.len().min(12)]
        ));
    }
    for warning in &report.warnings {
        lines.push(format!("    WARN: {}", learning::redact_secrets(warning)));
    }
    for info in &report.infos {
        lines.push(format!("    INFO: {}", learning::redact_secrets(info)));
    }
    if let Some(message) = &report.message {
        lines.push(format!("    {}", learning::redact_secrets(message)));
    }
    lines.push(
        if pl {
            "    meth: tylko metadata i heurystyki, bez sygnatur payloadów — ustalenia to wskazówki, nie dowód"
        } else {
            "    meth: metadata and heuristics only, no payload signatures — findings are hints, not proof"
        }
        .into(),
    );
    lines.join("\n")
}

pub fn report_json(report: &MethReport) -> String {
    let files: Vec<String> = report
        .files
        .iter()
        .map(|f| {
            let sections: Vec<String> = f
                .sections
                .iter()
                .map(|s| {
                    format!(
                        "{{\"name\":\"{}\",\"size\":{},\"entropy\":{:.3}}}",
                        json_escape(&s.name),
                        s.size,
                        s.entropy
                    )
                })
                .collect();
            let imports: Vec<String> = f
                .imports
                .iter()
                .map(|i| format!("\"{}\"", json_escape(i)))
                .collect();
            let findings: Vec<String> = f
                .findings
                .iter()
                .map(|x| {
                    format!(
                        "{{\"level\":\"{}\",\"text\":\"{}\"}}",
                        if x.warn { "WARN" } else { "INFO" },
                        json_escape(&learning::redact_secrets(&x.text))
                    )
                })
                .collect();
            format!(
                "{{\"path\":\"{}\",\"type\":\"{}\",\"size\":{},\"sha256\":\"{}\",\"entropy\":{:.3},\"strings\":{},\"source\":\"{}\",\"sections\":[{}],\"imports\":[{}],\"findings\":[{}]}}",
                json_escape(&f.path),
                json_escape(&f.kind),
                f.size,
                f.sha256,
                f.entropy,
                f.strings,
                json_escape(&f.source),
                sections.join(","),
                imports.join(","),
                findings.join(",")
            )
        })
        .collect();
    let warnings: Vec<String> = report
        .warnings
        .iter()
        .map(|w| format!("\"{}\"", json_escape(&learning::redact_secrets(w))))
        .collect();
    let infos: Vec<String> = report
        .infos
        .iter()
        .map(|w| format!("\"{}\"", json_escape(&learning::redact_secrets(w))))
        .collect();
    format!(
        "{{\"ok\":{},\"verdict\":\"{}\",\"files\":[{}],\"warnings\":[{}],\"infos\":[{}],\"duration_ms\":{}}}",
        report.verdict == Verdict::Ok,
        report.verdict.code(),
        files.join(","),
        warnings.join(","),
        infos.join(","),
        report.duration_ms
    )
}

pub fn synthetic_elf() -> Vec<u8> {
    let shstr: &[u8] = b"\0.text\0.symtab\0.strtab\0.shstrtab\0";
    let text: Vec<u8> = (0..2048u32).map(|i| (i % 16) as u8).collect();
    let symtab = vec![0u8; 48];
    let strtab: &[u8] = b"\0main\0dodaj\0";
    let ehsize = 64usize;
    let phentsize = 56usize;
    let phnum = 2usize;
    let text_off = ehsize + phnum * phentsize;
    let symtab_off = text_off + text.len();
    let strtab_off = symtab_off + symtab.len();
    let shstr_off = strtab_off + strtab.len();
    let shoff = shstr_off + shstr.len();
    let shentsize = 64usize;
    let shnum = 5usize;
    let mut d = vec![0u8; shoff + shnum * shentsize];
    d[0..4].copy_from_slice(b"\x7fELF");
    d[4] = 2;
    d[5] = 1;
    d[6] = 1;
    d[16..18].copy_from_slice(&3u16.to_le_bytes());
    d[18..20].copy_from_slice(&62u16.to_le_bytes());
    d[20..24].copy_from_slice(&1u32.to_le_bytes());
    d[0x20..0x28].copy_from_slice(&(ehsize as u64).to_le_bytes());
    d[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
    d[0x34..0x36].copy_from_slice(&(ehsize as u16).to_le_bytes());
    d[0x36..0x38].copy_from_slice(&(phentsize as u16).to_le_bytes());
    d[0x38..0x3a].copy_from_slice(&(phnum as u16).to_le_bytes());
    d[0x3a..0x3c].copy_from_slice(&(shentsize as u16).to_le_bytes());
    d[0x3c..0x3e].copy_from_slice(&(shnum as u16).to_le_bytes());
    d[0x3e..0x40].copy_from_slice(&4u16.to_le_bytes());
    let ph = ehsize;
    d[ph..ph + 4].copy_from_slice(&0x6474_e551u32.to_le_bytes());
    d[ph + 4..ph + 8].copy_from_slice(&6u32.to_le_bytes());
    let ph2 = ehsize + phentsize;
    d[ph2..ph2 + 4].copy_from_slice(&0x6474_e552u32.to_le_bytes());
    d[ph2 + 4..ph2 + 8].copy_from_slice(&4u32.to_le_bytes());
    d[text_off..text_off + text.len()].copy_from_slice(&text);
    d[symtab_off..symtab_off + symtab.len()].copy_from_slice(&symtab);
    d[strtab_off..strtab_off + strtab.len()].copy_from_slice(strtab);
    d[shstr_off..shstr_off + shstr.len()].copy_from_slice(shstr);
    let sections: [(u32, u32, usize, u64); 5] = [
        (0, 0, 0, 0),
        (1, 1, text_off, text.len() as u64),
        (7, 2, symtab_off, symtab.len() as u64),
        (15, 3, strtab_off, strtab.len() as u64),
        (23, 3, shstr_off, shstr.len() as u64),
    ];
    for (i, (name, sh_type, off, size)) in sections.iter().enumerate() {
        let base = shoff + i * shentsize;
        d[base..base + 4].copy_from_slice(&name.to_le_bytes());
        d[base + 4..base + 8].copy_from_slice(&sh_type.to_le_bytes());
        d[base + 0x18..base + 0x20].copy_from_slice(&(*off as u64).to_le_bytes());
        d[base + 0x20..base + 0x28].copy_from_slice(&size.to_le_bytes());
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn synthetic_elf_parses_with_hardening_and_symtab_warn() {
        let data = synthetic_elf();
        let sections = elf_sections(&data);
        let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&".text"), "{names:?}");
        assert!(names.contains(&".symtab"), "{names:?}");
        let text = sections.iter().find(|s| s.name == ".text").unwrap();
        assert!(text.entropy < ENTROPY_WARN, "{}", text.entropy);
        assert_eq!(elf_hardening(&data), Some((true, true, true)));
        let findings = findings_for(Path::new("synthetic"), "ELF", &sections, &[], &data, true);
        assert!(
            findings
                .iter()
                .any(|f| f.warn && f.text.contains(".symtab")),
            "{findings:?}"
        );
        assert!(
            !findings.iter().any(|f| f.text.contains("entropia")),
            "{findings:?}"
        );
        assert!(
            !findings.iter().any(|f| f.text.contains("PIE")),
            "{findings:?}"
        );
    }

    #[test]
    fn high_entropy_section_warns() {
        let mut state = 0x1234_5678u32;
        let data: Vec<u8> = (0..4096)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        let sections = vec![Section {
            name: ".packed".into(),
            size: data.len() as u64,
            entropy: entropy(&data),
        }];
        assert!(sections[0].entropy > ENTROPY_WARN);
        let findings = findings_for(Path::new("x"), "ELF", &sections, &[], &[], true);
        assert!(findings
            .iter()
            .any(|f| f.warn && f.text.contains("entropia")));
    }

    #[test]
    fn parse_rdza_json_fields() {
        let json = "{\"path\":\"cx80\",\"type\":\"ELF\",\"size\":4062080,\"sha256\":\"a12f\",\"entropy\":6.214,\"strings\":12017,\"sections\":[{\"name\":\".text\",\"size\":2762667,\"entropy\":6.125},{\"name\":\".symtab\",\"size\":138168,\"entropy\":3.291}],\"imports\":[\"libc.so.6\",\"libssl.so.3\"]}";
        let (sha, kind, sections, imports) = parse_rdza_json(json).unwrap();
        assert_eq!(sha, "a12f");
        assert_eq!(kind, "ELF");
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[1].name, ".symtab");
        assert_eq!(imports, vec!["libc.so.6", "libssl.so.3"]);
    }

    #[test]
    fn extension_mismatch_and_network_import() {
        let findings = findings_for(
            Path::new("obraz.png"),
            "ELF",
            &[],
            &["libssl.so.3".to_string()],
            &[],
            true,
        );
        assert!(findings
            .iter()
            .any(|f| f.warn && f.text.contains("rozszerzenie")));
        assert!(findings.iter().any(|f| f.warn && f.text.contains("libssl")));
        let declared = findings_for(
            Path::new("swapsrv"),
            "ELF",
            &[],
            &["libssl.so.3".to_string()],
            &[],
            true,
        );
        assert!(declared
            .iter()
            .any(|f| !f.warn && f.text.contains("deklarowany")));
    }

    #[test]
    fn analyze_synthetic_file_and_hash_change() {
        let dir = std::env::temp_dir().join(format!("zlom-ai-meth-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("synthetic");
        std::fs::write(&file, synthetic_elf()).unwrap();
        let home = dir.join("home");
        let first = analyze(Some(&file), None, Some(&home), Lang::Pl);
        assert_eq!(first.files.len(), 1);
        assert_eq!(first.verdict, Verdict::Warn);
        assert!(first.warnings.iter().any(|w| w.contains(".symtab")));
        assert!(home.join("tests/meth-hashes.rdza").is_file());
        let mut data = synthetic_elf();
        data.push(0);
        std::fs::write(&file, data).unwrap();
        let second = analyze(Some(&file), None, Some(&home), Lang::Pl);
        assert!(
            second.infos.iter().any(|i| i.contains("SHA-256 zmienił")),
            "{:?}",
            second.infos
        );
        assert!(report_json(&second).contains("\"verdict\":\"WARN\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_target_is_error() {
        let report = analyze(
            Some(Path::new("/nonexistent/zlom-ai-meth-xyz")),
            None,
            None,
            Lang::Pl,
        );
        assert_eq!(report.verdict, Verdict::Error);
    }
}
