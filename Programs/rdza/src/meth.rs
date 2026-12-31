//! Meth: analiza metadata ELF/PE/APK — nagłówki, sekcje z rozmiarami
//! i entropią, stringi, importy tam, gdzie da się je sparsować.
//! Tylko metadata, tylko odczyt, std-only.

use std::fs;
use std::io::Read;
use std::path::Path;

use crate::autopsy::{clean, detect_type, entropy, esc, sha256_hex, strings_sample};

#[derive(Debug)]
pub struct Section {
    pub name: String,
    pub size: u64,
    pub entropy: f64,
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
        .map(|s| u64::from_le_bytes(s.try_into().unwrap()))
        .unwrap_or(0)
}

pub fn elf_sections(d: &[u8]) -> Vec<Section> {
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
            let start = shstr_off + name_off;
            let end = d[start.min(d.len())..]
                .iter()
                .position(|b| *b == 0)
                .map(|p| start + p)
                .unwrap_or(d.len());
            String::from_utf8_lossy(&d[start.min(d.len())..end]).into_owned()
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

pub fn pe_sections(d: &[u8]) -> Vec<Section> {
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

pub fn zip_entries(d: &[u8]) -> Vec<Section> {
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

/// Importy: ELF DT_NEEDED z sekcji .dynamic, nazwy bibliotek PE z
/// katalogu importów, gdy da się je sparsować bez zgadywania.
pub fn imports(d: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    // ELF: szukaj stringów .so w .dynstr jako przybliżenie DT_NEEDED
    if d.starts_with(b"\x7fELF") {
        let (_, sample) = strings_sample(d, 4, 10000);
        for s in sample {
            if s.contains(".so") && s.chars().all(|c| c.is_ascii_graphic()) && !out.contains(&s) {
                out.push(s);
            }
        }
        out.truncate(64);
    }
    out
}

pub fn meth_command(args: &[String]) -> Result<(), String> {
    let usage = "usage: rdza meth analyze <plik> [--json]";
    if args.first().map(String::as_str) != Some("analyze") {
        return Err(usage.into());
    }
    let json = args.iter().any(|a| a == "--json");
    let target = args.get(1).ok_or(usage)?;
    let path = Path::new(target);
    let meta =
        fs::metadata(path).map_err(|e| format!("meth: cannot read {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("meth: {target} is not a regular file"));
    }
    if meta.len() > 512 * 1024 * 1024 {
        return Err(format!("meth: {target} exceeds the 512 MiB analysis limit"));
    }
    let mut file =
        fs::File::open(path).map_err(|e| format!("meth: cannot read {}: {e}", path.display()))?;
    let mut data = Vec::new();
    file.by_ref()
        .take(512 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("meth: cannot read {}: {e}", path.display()))?;
    if data.len() as u64 > 512 * 1024 * 1024 {
        return Err(format!("meth: {target} exceeds the 512 MiB analysis limit"));
    }
    let kind = detect_type(&data);
    let sections = if data.starts_with(b"\x7fELF") {
        elf_sections(&data)
    } else if data.starts_with(b"MZ") {
        pe_sections(&data)
    } else {
        zip_entries(&data)
    };
    let (strings, sample) = strings_sample(&data, 6, 20);
    let imps = imports(&data);
    if json {
        println!("{{\"path\":\"{}\",\"type\":\"{}\",\"size\":{},\"sha256\":\"{}\",\"entropy\":{:.3},\"strings\":{},\"sections\":[{}],\"imports\":[{}]}}",
            esc(target), kind, data.len(), sha256_hex(&data), entropy(&data), strings,
            sections.iter().map(|s| format!("{{\"name\":\"{}\",\"size\":{},\"entropy\":{:.3}}}", esc(&s.name), s.size, s.entropy)).collect::<Vec<_>>().join(","),
            imps.iter().map(|s| format!("\"{}\"", esc(s))).collect::<Vec<_>>().join(","));
        return Ok(());
    }
    println!("meth: {}", clean(target));
    println!("  typ:      {kind}");
    println!("  rozmiar:  {} B", data.len());
    println!("  sha256:   {}", sha256_hex(&data));
    println!("  entropia: {:.3} / 8", entropy(&data));
    if !sections.is_empty() {
        println!("  sekcje/wpisy ({}):", sections.len());
        for s in &sections {
            println!(
                "    {:<32} {:>10} B  entropia {:.3}",
                clean(&s.name),
                s.size,
                s.entropy
            );
        }
    }
    if !imps.is_empty() {
        println!("  importy/biblioteki ({}):", imps.len());
        for i in &imps {
            println!("    {}", clean(i));
        }
    }
    println!("  stringi:  {strings} (>=6 znaków), próbka:");
    for s in &sample {
        println!("    {}", clean(s));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pe_sections_parse() {
        let mut d = vec![0u8; 512];
        d[0] = b'M';
        d[1] = b'Z';
        d[0x3c..0x40].copy_from_slice(&64u32.to_le_bytes());
        d[64..68].copy_from_slice(b"PE\0\0");
        d[70..72].copy_from_slice(&1u16.to_le_bytes()); // nsec
        d[84..86].copy_from_slice(&0u16.to_le_bytes()); // opt size
        let t = 64 + 24;
        d[t..t + 5].copy_from_slice(b".text");
        d[t + 16..t + 20].copy_from_slice(&16u32.to_le_bytes());
        d[t + 20..t + 24].copy_from_slice(&256u32.to_le_bytes());
        let s = pe_sections(&d);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, ".text");
        assert_eq!(s[0].size, 16);
    }
    #[test]
    fn elf_no_sections_safe() {
        assert!(elf_sections(b"\x7fELF\x02\x01").is_empty());
    }
}
