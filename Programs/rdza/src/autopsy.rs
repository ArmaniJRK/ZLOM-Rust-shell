//! Autopsy: analiza kryminalistyczna plików i pakietów w RDZA.
//! Typ po magic bytes, SHA-256, entropia, stringi, nagłówki
//! ELF/PE/APK, listowanie archiwów tar/zip/deb, timeline katalogu,
//! duplikaty po hashu. Tylko odczyt, std-only.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
    let mut msg = data.to_vec();
    let bits = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for chunk in msg.chunks(64) {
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
            let ch = (e & f) ^ (!e & g);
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
        for (i, v) in [a, b, c, d, e, f, g, hh].iter().enumerate() {
            h[i] = h[i].wrapping_add(*v);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

pub fn entropy(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for b in data {
        counts[*b as usize] += 1;
    }
    let n = data.len() as f64;
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = *c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

pub fn detect_type(data: &[u8]) -> &'static str {
    match data {
        [0x7f, b'E', b'L', b'F', ..] => "ELF executable/library",
        [b'M', b'Z', ..] => "PE/COFF executable (MZ)",
        [b'P', b'K', 3, 4, ..] => "ZIP archive (APK/JAR possible)",
        [0x1f, 0x8b, ..] => "gzip archive",
        [b'B', b'Z', b'h', ..] => "bzip2 archive",
        [0xfd, b'7', b'z', b'X', b'Z', 0, ..] => "xz archive",
        [0x28, 0xb5, 0x2f, 0xfd, ..] => "zstd archive",
        [b'7', b'z', 0xbc, 0xaf, 0x27, 0x1c, ..] => "7z archive",
        [b'R', b'a', b'r', b'!', ..] => "RAR archive",
        [b'!', b'<', b'a', b'r', b'c', b'h', b'>', ..] => "ar archive (.deb/static lib)",
        [0x89, b'P', b'N', b'G', ..] => "PNG image",
        [0xff, 0xd8, 0xff, ..] => "JPEG image",
        [b'%', b'P', b'D', b'F', ..] => "PDF document",
        [b'#', b'!', ..] => "script with shebang",
        _ if data.len() > 262 && &data[257..262] == b"ustar" => "tar archive",
        _ if !data.is_empty()
            && data
                .iter()
                .all(|b| *b == b'\n' || *b == b'\r' || *b == b'\t' || (0x20..0x7f).contains(b)) =>
        {
            "text"
        }
        _ => "unknown binary",
    }
}

pub fn strings_sample(data: &[u8], min: usize, max: usize) -> (usize, Vec<String>) {
    let mut count = 0;
    let mut out = Vec::new();
    let mut cur = Vec::new();
    for b in data.iter().chain(std::iter::once(&0u8)) {
        if (0x20..0x7f).contains(b) {
            cur.push(*b);
        } else {
            if cur.len() >= min {
                count += 1;
                if out.len() < max {
                    out.push(String::from_utf8_lossy(&cur).into_owned());
                }
            }
            cur.clear();
        }
    }
    (count, out)
}

fn header_notes(data: &[u8]) -> Vec<String> {
    let mut n = Vec::new();
    if data.starts_with(b"\x7fELF") && data.len() >= 20 {
        let class = match data[4] {
            1 => "32-bit",
            2 => "64-bit",
            _ => "?",
        };
        let endian = match data[5] {
            1 => "little-endian",
            2 => "big-endian",
            _ => "?",
        };
        let machine = u16::from_le_bytes([data[18], data[19]]);
        let arch = match machine {
            0x3e => "x86_64",
            0xb7 => "aarch64",
            0x28 => "arm",
            3 => "x86",
            _ => "other",
        };
        n.push(format!(
            "ELF {class} {endian} arch={arch} (e_machine={machine})"
        ));
    }
    if data.starts_with(b"MZ") && data.len() >= 0x40 {
        let pe = u32::from_le_bytes([data[0x3c], data[0x3d], data[0x3e], data[0x3f]]) as usize;
        if data.get(pe..pe + 4) == Some(b"PE\0\0") {
            n.push(format!("PE signature at offset {pe}"));
        } else {
            n.push("MZ header without PE signature (DOS/stub)".into());
        }
    }
    n
}

pub fn archive_listing(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    // ZIP/APK: central directory file names
    if data.starts_with(b"PK\x03\x04") {
        let mut i = 0;
        while i + 46 <= data.len() {
            if &data[i..i + 4] == b"PK\x01\x02" {
                let name_len = u16::from_le_bytes([data[i + 28], data[i + 29]]) as usize;
                if let Some(name) = data.get(i + 46..i + 46 + name_len) {
                    out.push(String::from_utf8_lossy(name).into_owned());
                }
                i += 46 + name_len;
            } else {
                i += 1;
            }
            if out.len() >= 200 {
                break;
            }
        }
    }
    // tar: 512-byte headers
    if data.len() > 262 && &data[257..262] == b"ustar" {
        let mut off = 0;
        while off + 512 <= data.len() && out.len() < 200 {
            let name = String::from_utf8_lossy(&data[off..off + 100])
                .trim_end_matches('\0')
                .to_string();
            if name.is_empty() {
                break;
            }
            let size_s = String::from_utf8_lossy(&data[off + 124..off + 136]);
            let size = usize::from_str_radix(size_s.trim_matches(|c| c == '\0' || c == ' '), 8)
                .unwrap_or(0);
            out.push(format!("{name} ({size} B)"));
            off += 512 + size.div_ceil(512) * 512;
        }
    }
    // ar/.deb members
    if data.starts_with(b"!<arch>\n") {
        let mut off = 8;
        while off + 60 <= data.len() && out.len() < 200 {
            let name = String::from_utf8_lossy(&data[off..off + 16])
                .trim()
                .to_string();
            let size_s = String::from_utf8_lossy(&data[off + 48..off + 58]);
            let size: usize = size_s.trim().parse().unwrap_or(0);
            out.push(format!("{name} ({size} B)"));
            off += 60 + size + (size % 2);
        }
    }
    out
}

#[derive(Debug)]
pub struct Report {
    pub path: String,
    pub kind: &'static str,
    pub size: u64,
    pub sha256: String,
    pub entropy: f64,
    pub modified: Option<SystemTime>,
    pub strings: usize,
    pub sample: Vec<String>,
    pub notes: Vec<String>,
    pub listing: Vec<String>,
}

pub fn analyze_file(path: &Path) -> Result<Report, String> {
    if fs::metadata(path)
        .map(|meta| meta.len() > 512 * 1024 * 1024)
        .unwrap_or(false)
    {
        return Err(format!(
            "autopsy: {} exceeds the 512 MiB analysis limit",
            path.display()
        ));
    }
    let data =
        fs::read(path).map_err(|e| format!("autopsy: cannot read {}: {e}", path.display()))?;
    let meta = fs::metadata(path).ok();
    let (strings, sample) = strings_sample(&data, 6, 10);
    let mut notes = header_notes(&data);
    let ent = entropy(&data);
    if ent > 7.5 {
        notes.push("high entropy: possibly packed/encrypted".into());
    }
    Ok(Report {
        path: path.display().to_string(),
        kind: detect_type(&data),
        size: data.len() as u64,
        sha256: sha256_hex(&data),
        entropy: ent,
        modified: meta.and_then(|m| m.modified().ok()),
        strings,
        sample,
        notes,
        listing: archive_listing(&data),
    })
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn report_json(r: &Report) -> String {
    format!("{{\"path\":\"{}\",\"type\":\"{}\",\"size\":{},\"sha256\":\"{}\",\"entropy\":{:.3},\"strings\":{},\"notes\":[{}],\"listing\":[{}]}}",
        esc(&r.path), r.kind, r.size, r.sha256, r.entropy, r.strings,
        r.notes.iter().map(|n| format!("\"{}\"", esc(n))).collect::<Vec<_>>().join(","),
        r.listing.iter().map(|n| format!("\"{}\"", esc(n))).collect::<Vec<_>>().join(","))
}

pub fn print_report(r: &Report) {
    println!("autopsy: {}", r.path);
    println!("  typ:       {}", r.kind);
    println!("  rozmiar:   {} B", r.size);
    println!("  sha256:    {}", r.sha256);
    println!("  entropia:  {:.3} / 8", r.entropy);
    if let Some(t) = r.modified {
        println!("  mtime:     {:?}", t);
    }
    println!("  stringi:   {} (>=6 znaków)", r.strings);
    for s in &r.sample {
        println!("    {s}");
    }
    for n in &r.notes {
        println!("  uwaga:     {n}");
    }
    if !r.listing.is_empty() {
        println!("  zawartość archiwum ({}):", r.listing.len());
        for e in r.listing.iter().take(50) {
            println!("    {e}");
        }
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    fn inner(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        if depth > 32 || out.len() >= 100_000 {
            return;
        }
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                // Bez podążania za symlinkami: cykl linków zapętlał
                // rekurencję, a link na zewnątrz wyciągał analizę poza katalog.
                if p.is_symlink() {
                    continue;
                }
                if p.is_dir() {
                    inner(&p, out, depth + 1);
                } else if p.is_file() {
                    out.push(p);
                }
            }
        }
    }
    inner(dir, out, 0)
}

pub fn autopsy_command(args: &[String]) -> Result<(), String> {
    let usage =
        "usage: rdza autopsy analyze <plik|katalog> [--json] | timeline <katalog> | hash <plik>";
    let sub = args.first().map(String::as_str).ok_or(usage)?;
    let json = args.iter().any(|a| a == "--json");
    let target = args.get(1).ok_or(usage)?;
    let path = Path::new(target);
    match sub {
        "hash" => {
            let r = analyze_file(path)?;
            println!("{}  {}", r.sha256, r.path);
            Ok(())
        }
        "analyze" if path.is_dir() => {
            let mut files = Vec::new();
            walk(path, &mut files);
            files.sort();
            let mut by_hash: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut reports = Vec::new();
            for f in &files {
                if let Ok(r) = analyze_file(f) {
                    by_hash
                        .entry(r.sha256.clone())
                        .or_default()
                        .push(r.path.clone());
                    reports.push(r);
                }
            }
            if json {
                println!(
                    "[{}]",
                    reports
                        .iter()
                        .map(report_json)
                        .collect::<Vec<_>>()
                        .join(",")
                );
            } else {
                for r in &reports {
                    print_report(r);
                }
                let dups: Vec<_> = by_hash.values().filter(|v| v.len() > 1).collect();
                println!(
                    "autopsy: {} plików, {} grup duplikatów",
                    reports.len(),
                    dups.len()
                );
                for d in dups {
                    println!("  duplikat: {}", d.join(" = "));
                }
            }
            Ok(())
        }
        "analyze" => {
            let r = analyze_file(path)?;
            if json {
                println!("{}", report_json(&r));
            } else {
                print_report(&r);
            }
            Ok(())
        }
        "timeline" => {
            let mut files = Vec::new();
            if path.is_dir() {
                walk(path, &mut files);
            } else {
                files.push(path.to_path_buf());
            }
            let mut rows: Vec<(SystemTime, PathBuf, u64)> = files
                .iter()
                .filter_map(|f| {
                    let m = fs::metadata(f).ok()?;
                    Some((m.modified().ok()?, f.clone(), m.len()))
                })
                .collect();
            rows.sort_by_key(|r| r.0);
            for (t, f, size) in rows {
                println!("{:?}  {:>10}  {}", t, size, f.display());
            }
            Ok(())
        }
        _ => Err(usage.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sha256_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn detect_and_entropy() {
        assert_eq!(detect_type(b"\x7fELF\x02\x01"), "ELF executable/library");
        assert_eq!(detect_type(b"hello world\n"), "text");
        assert!(entropy(&[7u8; 100]) < 0.01);
        assert!(entropy(&(0u8..=255).collect::<Vec<_>>()) > 7.9);
    }
    #[test]
    fn ar_listing() {
        let mut d = b"!<arch>\n".to_vec();
        let hdr = format!(
            "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
            "debian-binary/", "0", "0", "0", "100644", "4"
        );
        d.append(&mut hdr.as_bytes().to_vec());
        d.extend_from_slice(b"2.0\n");
        assert_eq!(archive_listing(&d), vec!["debian-binary/ (4 B)"]);
    }
}
