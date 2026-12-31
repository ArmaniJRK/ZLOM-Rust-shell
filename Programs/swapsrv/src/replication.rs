//! Replikacja między serwerami SWAPSRV: pull/push synchronizacja
//! modułów i artefaktów z weryfikacją SHA-256 i autoryzacją tokenem.
//!
//! Protokół: `GET /replication/manifest` zwraca manifest w formacie
//! .rdza (powtarzane bloki `artifact { ... }` z nazwą, wersją,
//! plikiem, rozmiarem, sha256 i metadata). Pull porównuje manifest
//! zdalny z lokalnym katalogiem i pobiera tylko brakujące/zmienione
//! artefakty (`GET /module/<nazwa>/<wersja>/<plik>`), push wysyła
//! lokalne artefakty, których zdalny serwer nie ma (`PUT`, wymaga
//! tam `upload = true` i tokenu użytkownika z prawem publikacji).
//!
//! Zasady jak wszędzie w SWAPSRV: checksum weryfikowany przed
//! zapisem, brak cichego nadpisywania (różna zawartość pod tą samą
//! nazwą/wersją/plikiem to konflikt, nadpisuje tylko `--force`),
//! zapis atomowy (tmp + rename), pliki 0644, metadata per artefakt
//! zachowywane (kind/platform/arch/rustc/abi/executable/signature/owner).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{
    list_modules, rdza_escape, request, request_ext, sha256, valid_name, write_artifact_atomic,
    write_metadata, ArtifactKind,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub name: String,
    pub version: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub kind: String,
    pub platform: String,
    pub arch: String,
    pub rustc: String,
    pub abi: String,
    pub executable: bool,
    pub signature: String,
    pub owner: String,
}

impl ManifestEntry {
    fn key(&self) -> (String, String, String) {
        (self.name.clone(), self.version.clone(), self.file.clone())
    }
    fn label(&self) -> String {
        format!("{}/{}/{}", self.name, self.version, self.file)
    }
    fn valid(&self) -> bool {
        // Pola metadata z obcego manifestu trafiają do module.rdza
        // i nagłówków: ogranicz długość i kształt (kind/platform
        // muszą być znane, owner to nazwa użytkownika albo pusta —
        // inaczej zdalny serwer przypisałby artefakt cudzemu
        // użytkownikowi i zjadł jego quota).
        let field_ok =
            |v: &str| v.len() <= 256 && !v.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f);
        valid_name(&self.name)
            && valid_name(&self.version)
            && valid_name(&self.file)
            && self.file != "module.rdza"
            && self.sha256.len() == 64
            && self.sha256.chars().all(|c| c.is_ascii_hexdigit())
            && (self.kind.is_empty() || ArtifactKind::parse(&self.kind).is_some())
            && (self.platform.is_empty()
                || crate::platform::Platform::parse(&self.platform).is_some())
            && (self.owner.is_empty() || valid_name(&self.owner))
            && [&self.arch, &self.rustc, &self.abi, &self.signature]
                .iter()
                .all(|v| field_ok(v))
    }
}

/// Manifest lokalnego katalogu modułów (źródło prawdy: pliki na
/// dysku + metadata, sha256 liczony z zawartości).
pub fn local_manifest(root: &Path) -> Vec<ManifestEntry> {
    let mut out = Vec::new();
    for (name, versions) in list_modules(root) {
        for v in versions {
            out.push(ManifestEntry {
                name: name.clone(),
                version: v.version,
                file: v.file,
                size: v.size,
                sha256: v.sha256,
                kind: v.kind,
                platform: v.platform,
                arch: v.arch,
                rustc: v.rustc,
                abi: v.abi,
                executable: v.executable,
                signature: v.signature,
                owner: v.owner,
            });
        }
    }
    out
}

fn esc(s: &str) -> String {
    rdza_escape(s)
}

/// Manifest jako tekst .rdza (format endpointu i zapisu na dysk).
pub fn manifest_text(entries: &[ManifestEntry]) -> String {
    let mut out = String::from("# SWAPSRV replication manifest (.rdza)\n");
    for e in entries {
        out.push_str(&format!(
            "artifact {{\n    name = \"{}\"\n    version = \"{}\"\n    file = \"{}\"\n    size = {}\n    sha256 = \"{}\"\n    kind = \"{}\"\n    platform = \"{}\"\n    arch = \"{}\"\n    rustc = \"{}\"\n    abi = \"{}\"\n    executable = {}\n    signature = \"{}\"\n    owner = \"{}\"\n}}\n",
            esc(&e.name), esc(&e.version), esc(&e.file), e.size, e.sha256,
            esc(&e.kind), esc(&e.platform), esc(&e.arch), esc(&e.rustc),
            esc(&e.abi), e.executable, esc(&e.signature), esc(&e.owner)
        ));
    }
    out
}

pub fn parse_manifest(text: &str) -> Result<Vec<ManifestEntry>, String> {
    let doc = crate::format::parse(text)?;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for b in doc.blocks_named("artifact") {
        let size = match b.get("size") {
            Some(crate::format::Value::Number(n)) => n
                .parse::<u64>()
                .map_err(|_| "manifest: zły size".to_string())?,
            // Brak size tolerowany (stare manifesty), ale obecny
            // o złym typie to malformed manifest, nie size=0.
            Some(_) => return Err("manifest: zły size".to_string()),
            None => 0,
        };
        let entry = ManifestEntry {
            name: b.get_str("name").unwrap_or("").to_string(),
            version: b.get_str("version").unwrap_or("").to_string(),
            file: b.get_str("file").unwrap_or("").to_string(),
            size,
            sha256: b.get_str("sha256").unwrap_or("").to_string(),
            kind: b.get_str("kind").unwrap_or("").to_string(),
            platform: b.get_str("platform").unwrap_or("").to_string(),
            arch: b.get_str("arch").unwrap_or("").to_string(),
            rustc: b.get_str("rustc").unwrap_or("").to_string(),
            abi: b.get_str("abi").unwrap_or("").to_string(),
            executable: b.get_bool("executable").unwrap_or(false),
            signature: b.get_str("signature").unwrap_or("").to_string(),
            owner: b.get_str("owner").unwrap_or("").to_string(),
        };
        if !entry.valid() {
            return Err(format!("manifest: nieprawidłowy wpis {}", entry.label()));
        }
        if out.len() >= 100_000 {
            return Err("manifest: za dużo wpisów (limit 100000)".into());
        }
        // Duplikat klucza: pull pobierałby dwa razy (drugi jako
        // konflikt/nadpisanie), push widział tylko ostatni.
        if !seen.insert(entry.key()) {
            return Err(format!("manifest: duplikat wpisu {}", entry.label()));
        }
        out.push(entry);
    }
    Ok(out)
}

/// Pobiera manifest zdalnego serwera (token wymagany, jeśli zdalny
/// serwer ma token/użytkowników; 401/403 zwracane jako błąd).
pub fn fetch_manifest(server: &str, token: Option<&str>) -> Result<Vec<ManifestEntry>, String> {
    let r = request(server, "GET", "/replication/manifest", token, &[])?;
    if r.status != 200 {
        return Err(format!(
            "manifest: HTTP {}: {}",
            r.status,
            String::from_utf8_lossy(&r.body).trim()
        ));
    }
    parse_manifest(&String::from_utf8_lossy(&r.body))
}

#[derive(Debug, Clone, Default)]
pub struct SyncOptions {
    /// Nadpisuj artefakty o innej zawartości (bez tego: konflikt).
    pub force: bool,
    /// Tylko policz, nic nie zapisuj/wysyłaj.
    pub dry_run: bool,
    /// Synchronizuj tylko ten moduł.
    pub only_name: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SyncReport {
    pub downloaded: usize,
    pub uploaded: usize,
    pub skipped: usize,
    pub bytes: u64,
    pub conflicts: Vec<String>,
    pub failed: Vec<String>,
    pub dry_run: bool,
}

impl SyncReport {
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty() && self.failed.is_empty()
    }
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{}pobrano {}, wysłano {}, pominięto {} (identyczne), {} B",
            if self.dry_run { "dry-run: " } else { "" },
            self.downloaded,
            self.uploaded,
            self.skipped,
            self.bytes
        );
        for c in &self.conflicts {
            s.push_str(&format!("\nkonflikt (inna zawartość, użyj --force): {c}"));
        }
        for f in &self.failed {
            s.push_str(&format!("\nbłąd: {f}"));
        }
        s
    }
    fn merge(&mut self, other: SyncReport) {
        self.downloaded += other.downloaded;
        self.uploaded += other.uploaded;
        self.skipped += other.skipped;
        self.bytes += other.bytes;
        self.conflicts.extend(other.conflicts);
        self.failed.extend(other.failed);
    }
}

/// Limit łącznego transferu jednej synchronizacji: manifest
/// z obcego serwera nie może bez końca zapełniać dysku pull-em.
const MAX_SYNC_BYTES: u64 = 1024 * 1024 * 1024;

fn wanted(opts: &SyncOptions, name: &str) -> bool {
    opts.only_name.as_deref().map(|n| n == name).unwrap_or(true)
}

fn local_path(root: &Path, e: &ManifestEntry) -> PathBuf {
    root.join(&e.name).join(&e.version).join(&e.file)
}

fn existing_sha(path: &Path) -> Option<String> {
    if path
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    if !file.metadata().map(|m| m.is_file()).unwrap_or(false) {
        return None;
    }
    use std::io::Read as _;
    let mut hasher = sha256::Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize_hex())
}

/// Zapis artefaktu + metadata po pull (atomowo, 0644).
fn store_local(root: &Path, e: &ManifestEntry, data: &[u8]) -> Result<(), String> {
    let dir = root.join(&e.name).join(&e.version);
    // istniejące katalogi nie mogą uciekać symlinkiem poza root
    for anc in [root.join(&e.name), dir.clone()] {
        if anc.exists() && !crate::inside_root(root, &anc) {
            return Err(format!("{}: ścieżka ucieka poza root", e.label()));
        }
    }
    let target = dir.join(&e.file);
    if target
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(format!("{}: symlink odrzucony", e.label()));
    }
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    write_artifact_atomic(&dir, &target, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o644));
    }
    let meta = format!(
        "module {{\n    name = \"{}\"\n    version = \"{}\"\n    kind = \"{}\"\n    platform = \"{}\"\n    arch = \"{}\"\n    rustc = \"{}\"\n    abi = \"{}\"\n    executable = {}\n    signature = \"{}\"\n    sha256 = \"{}\"\n    owner = \"{}\"\n    original_name = \"{}\"\n}}\n",
        esc(&e.name), esc(&e.version), esc(&e.kind), esc(&e.platform),
        esc(&e.arch), esc(&e.rustc), esc(&e.abi), e.executable,
        esc(&e.signature), e.sha256, esc(&e.owner), esc(&e.file)
    );
    write_metadata(
        &dir,
        &e.file,
        &meta,
        e.kind == "source" || !dir.join("module.rdza").exists(),
    );
    Ok(())
}

/// Pull: zdalny serwer -> lokalny katalog. Pobiera tylko brakujące
/// (albo przy --force zmienione) artefakty, weryfikuje SHA-256
/// z manifestu i nagłówka odpowiedzi przed zapisem.
pub fn replicate_pull(
    root: &Path,
    server: &str,
    token: Option<&str>,
    opts: &SyncOptions,
) -> Result<SyncReport, String> {
    let remote = fetch_manifest(server, token)?;
    let mut report = SyncReport {
        dry_run: opts.dry_run,
        ..SyncReport::default()
    };
    for e in remote.iter().filter(|e| wanted(opts, &e.name)) {
        let path = local_path(root, e);
        match existing_sha(&path) {
            Some(sha) if sha == e.sha256 => {
                report.skipped += 1;
                continue;
            }
            Some(_) if !opts.force => {
                report.conflicts.push(e.label());
                continue;
            }
            _ => {}
        }
        if report.bytes.saturating_add(e.size) > MAX_SYNC_BYTES {
            report.failed.push(format!(
                "{}: przekroczony limit synchronizacji {MAX_SYNC_BYTES} B",
                e.label()
            ));
            continue;
        }
        if opts.dry_run {
            report.downloaded += 1;
            report.bytes += e.size;
            continue;
        }
        let url = format!("/module/{}/{}/{}", e.name, e.version, e.file);
        match request(server, "GET", &url, token, &[]) {
            Ok(r) if r.status == 200 => {
                let actual = sha256::sha256_hex(&r.body);
                let header_ok = r.header("X-Sha256").map(|h| h == e.sha256).unwrap_or(false);
                if actual != e.sha256 || !header_ok || r.body.len() as u64 != e.size {
                    report.failed.push(format!(
                        "{}: checksum niezgodny (manifest {}, pobrano {})",
                        e.label(),
                        e.sha256,
                        actual
                    ));
                    continue;
                }
                if let Some(kind) = ArtifactKind::parse(&e.kind) {
                    if let Err(err) = kind.validate(&r.body) {
                        report.failed.push(format!("{}: {err}", e.label()));
                        continue;
                    }
                }
                match store_local(root, e, &r.body) {
                    Ok(()) => {
                        report.downloaded += 1;
                        report.bytes += r.body.len() as u64;
                    }
                    Err(err) => report.failed.push(err),
                }
            }
            Ok(r) => report.failed.push(format!(
                "{}: HTTP {}: {}",
                e.label(),
                r.status,
                String::from_utf8_lossy(&r.body).trim()
            )),
            Err(err) => report.failed.push(format!("{}: {err}", e.label())),
        }
    }
    Ok(report)
}

/// Push: lokalny katalog -> zdalny serwer. Wysyła tylko artefakty,
/// których zdalny manifest nie ma (albo przy --force zmienione);
/// zdalny serwer egzekwuje token, prawo publikacji, limity i quota.
pub fn replicate_push(
    root: &Path,
    server: &str,
    token: Option<&str>,
    opts: &SyncOptions,
) -> Result<SyncReport, String> {
    let remote = fetch_manifest(server, token)?;
    let remote_map: HashMap<(String, String, String), &ManifestEntry> =
        remote.iter().map(|e| (e.key(), e)).collect();
    let mut report = SyncReport {
        dry_run: opts.dry_run,
        ..SyncReport::default()
    };
    for e in local_manifest(root)
        .iter()
        .filter(|e| wanted(opts, &e.name))
    {
        match remote_map.get(&e.key()) {
            Some(r) if r.sha256 == e.sha256 => {
                report.skipped += 1;
                continue;
            }
            Some(_) if !opts.force => {
                report.conflicts.push(e.label());
                continue;
            }
            _ => {}
        }
        if report.bytes.saturating_add(e.size) > MAX_SYNC_BYTES {
            report.failed.push(format!(
                "{}: przekroczony limit synchronizacji {MAX_SYNC_BYTES} B",
                e.label()
            ));
            continue;
        }
        if opts.dry_run {
            report.uploaded += 1;
            report.bytes += e.size;
            continue;
        }
        let data = match fs::read(local_path(root, e)) {
            Ok(d) => d,
            Err(err) => {
                report.failed.push(format!("{}: {err}", e.label()));
                continue;
            }
        };
        if sha256::sha256_hex(&data) != e.sha256 {
            report.failed.push(format!(
                "{}: lokalny checksum zmienił się w trakcie",
                e.label()
            ));
            continue;
        }
        let mut headers = vec![
            ("X-Sha256", e.sha256.clone()),
            // replikacja zachowuje dokładną nazwę pliku (bez .rdza)
            ("X-Keep-Extension", "1".to_string()),
        ];
        if opts.force {
            headers.push(("X-Force", "1".to_string()));
        }
        if !e.kind.is_empty() {
            headers.push(("X-Artifact-Kind", e.kind.clone()));
        }
        if !e.platform.is_empty() {
            headers.push(("X-Artifact-Platform", e.platform.clone()));
        }
        if !e.arch.is_empty() {
            headers.push(("X-Artifact-Arch", e.arch.clone()));
        }
        if !e.rustc.is_empty() {
            headers.push(("X-Artifact-Rustc", e.rustc.clone()));
        }
        if !e.abi.is_empty() {
            headers.push(("X-Artifact-Abi", e.abi.clone()));
        }
        if e.executable {
            headers.push(("X-Executable", "1".to_string()));
        }
        if !e.signature.is_empty() {
            headers.push(("X-Signature", e.signature.clone()));
        }
        let url = format!("/module/{}/{}/{}", e.name, e.version, e.file);
        match request_ext(server, "PUT", &url, token, &data, &headers) {
            Ok(r) if r.status == 201 => {
                report.uploaded += 1;
                report.bytes += data.len() as u64;
            }
            Ok(r) => report.failed.push(format!(
                "{}: HTTP {}: {}",
                e.label(),
                r.status,
                String::from_utf8_lossy(&r.body).trim()
            )),
            Err(err) => report.failed.push(format!("{}: {err}", e.label())),
        }
    }
    Ok(report)
}

/// Sync dwukierunkowy: najpierw pull, potem push. Konflikty
/// (inna zawartość po obu stronach) zostają zgłoszone, nie
/// rozstrzygane po cichu — rozstrzyga je człowiek z --force.
pub fn replicate_sync(
    root: &Path,
    server: &str,
    token: Option<&str>,
    opts: &SyncOptions,
) -> Result<SyncReport, String> {
    let mut report = replicate_pull(root, server, token, opts)?;
    let pushed = replicate_push(root, server, token, opts)?;
    report.merge(pushed);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip() {
        let entries = vec![ManifestEntry {
            name: "witaj".into(),
            version: "1.0.0".into(),
            file: "libwitaj.rlib".into(),
            size: 42,
            sha256: "ab".repeat(32),
            kind: "rlib".into(),
            platform: "linux-x86_64".into(),
            arch: "x86_64".into(),
            rustc: "rustc 1.85.0".into(),
            abi: "gnu".into(),
            executable: false,
            signature: "hmac-sha256:xyz".into(),
            owner: "alice".into(),
        }];
        let parsed = parse_manifest(&manifest_text(&entries)).unwrap();
        assert_eq!(parsed, entries);
    }

    #[test]
    fn manifest_rejects_traversal() {
        let text = "artifact {\n    name = \"..\"\n    version = \"1.0.0\"\n    file = \"x.txt\"\n    size = 1\n    sha256 = \"".to_string()
            + &"ab".repeat(32)
            + "\"\n}\n";
        assert!(parse_manifest(&text).is_err());
    }
}
