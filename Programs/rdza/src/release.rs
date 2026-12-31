//! Podpisywanie wydań RDZA i kanały aktualizacji (podstawowe).
//!
//! `rdza release sign <plik> --version X [--name N]
//!   [--channel stable|beta|nightly] --key-file K [-o manifest.rdza]`
//! pisze manifest `.rdza` (blok `release`): nazwa, wersja, kanał,
//! plik, rozmiar, SHA-256 i podpis. Podpisywany jest kanoniczny
//! payload z metadanymi i SHA-256 (nie sam plik), więc podmiana
//! wersji/kanału w manifeście też łamie podpis. Klucz `.pem` =
//! Ed25519 przez openssl (jak `rdza module sign`), inny plik klucza
//! = HMAC-SHA256. Bez klucza tylko jawne `--unsigned`.
//!
//! `rdza release verify <manifest> [--key-file K]
//!   [--require-signature] [--dir KATALOG]` sprawdza SHA-256 pliku
//! (względem katalogu manifestu) i podpis, gdy podano klucz.
//!
//! `rdza release check <manifest> [--channel K] [--current X]`
//! kanał aktualizacji: stable widzi tylko stable, beta widzi
//! beta+stable, nightly wszystkie; wersja prerelease nie może być
//! stable. Manifest może mieć wiele bloków `release` (indeks
//! kanału) — wybierana jest najwyższa dopuszczona wersja.
//! Wypisuje `status=update-available|up-to-date|not-in-channel`.
//! Bez sieci: manifest to lokalny plik (pobranie np. ze SWAPSRV
//! przez `rdza module install`/`swapsrv get`); auto-aktualizacja
//! binarki świadomie poza zakresem — check tylko raportuje.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::module_registry::{sha256_hex, sign_ed25519, sign_hmac, verify_signature};
use crate::native::SemVer;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    Stable = 0,
    Beta = 1,
    Nightly = 2,
}

impl Channel {
    pub fn parse(s: &str) -> Result<Channel, String> {
        match s.to_ascii_lowercase().as_str() {
            "stable" => Ok(Channel::Stable),
            "beta" => Ok(Channel::Beta),
            "nightly" => Ok(Channel::Nightly),
            other => Err(format!(
                "rdza release: nieznany kanał {other:?} (stable|beta|nightly)"
            )),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
            Channel::Nightly => "nightly",
        }
    }
    /// Czy użytkownik tego kanału widzi wydanie z kanału `release`.
    pub fn accepts(self, release: Channel) -> bool {
        release <= self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub name: String,
    pub version: String,
    pub channel: Channel,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub signature: String,
    pub created: u64,
}

impl Release {
    /// Kanoniczny payload podpisu (stabilny format, wersjonowany).
    pub fn payload(&self) -> String {
        format!(
            "rdza-release-v1\nname={}\nversion={}\nchannel={}\nfile={}\nsize={}\nsha256={}\n",
            self.name,
            self.version,
            self.channel.name(),
            self.file,
            self.size,
            self.sha256
        )
    }
    pub fn semver(&self) -> Result<SemVer, String> {
        SemVer::parse(&self.version)
            .ok_or_else(|| format!("rdza release: wersja {:?} nie jest semver", self.version))
    }
    pub fn to_rdza(&self) -> String {
        format!(
            "# manifest wydania RDZA (rdza release sign); nie edytuj ręcznie\n\
             release {{\n    name = {:?}\n    version = {:?}\n    channel = {:?}\n    \
             file = {:?}\n    size = {}\n    sha256 = {:?}\n    signature = {:?}\n    \
             created = {}\n}}\n",
            self.name,
            self.version,
            self.channel.name(),
            self.file,
            self.size,
            self.sha256,
            self.signature,
            self.created
        )
    }
}

/// Parsuje manifest z jednym lub wieloma blokami `release`.
pub fn parse_releases(text: &str) -> Result<Vec<Release>, String> {
    let doc = crate::format::parse(text).map_err(|e| format!("rdza release: manifest: {e}"))?;
    let mut out = Vec::new();
    for b in doc.blocks_named("release") {
        let req = |k: &str| {
            b.get_str(k)
                .map(|s| s.to_string())
                .ok_or_else(|| format!("rdza release: manifest bez pola {k}"))
        };
        let num = |k: &str| -> u64 {
            b.assignments
                .iter()
                .find(|a| a.key == k)
                .and_then(|a| match &a.value {
                    crate::format::Value::Number(n) => n.parse().ok(),
                    _ => None,
                })
                .unwrap_or(0)
        };
        let release = Release {
            name: req("name")?,
            version: req("version")?,
            channel: Channel::parse(&req("channel")?)?,
            file: req("file")?,
            size: num("size"),
            sha256: req("sha256")?,
            signature: b.get_str("signature").unwrap_or("").to_string(),
            created: num("created"),
        };
        release.semver()?;
        // file trafia do dir.join(file) przy weryfikacji: traversal
        // czytałby dowolny plik jako artefakt wydania.
        if release.file.is_empty()
            || release.file.len() > 255
            || release.file.contains(['/', '\\'])
            || release.file == "."
            || release.file == ".."
            || release.name.is_empty()
            || release.name.len() > 64
            || !release
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || release.name.contains("..")
        {
            return Err("rdza release: invalid name/file in manifest".into());
        }
        if release.sha256.len() != 64 || !release.sha256.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("rdza release: sha256 w manifeście nie jest 64-znakowym hex".into());
        }
        out.push(release);
    }
    if out.is_empty() {
        return Err("rdza release: manifest bez bloku release".into());
    }
    Ok(out)
}

/// Podpisuje payload: `.pem` = Ed25519 (openssl), inaczej HMAC-SHA256.
pub fn sign_release(release: &mut Release, key_file: &Path) -> Result<(), String> {
    let payload = release.payload();
    release.signature = if key_file.extension().is_some_and(|e| e == "pem") {
        sign_ed25519(key_file, payload.as_bytes())?
    } else {
        let key = fs::read(key_file)
            .map_err(|e| format!("rdza release: klucz {}: {e}", key_file.display()))?;
        if key.len() < 16 {
            return Err("rdza release: klucz HMAC krótszy niż 16 bajtów".into());
        }
        sign_hmac(&key, payload.as_bytes())
    };
    Ok(())
}

/// Weryfikuje podpis payloadu. `key_file`: `.pem` = klucz publiczny
/// Ed25519 (openssl pkeyutl -verify), inaczej klucz HMAC.
pub fn verify_release_signature(release: &Release, key_file: &Path) -> Result<bool, String> {
    if release.signature.is_empty() {
        return Ok(false);
    }
    let payload = release.payload();
    if let Some(hex) = release.signature.strip_prefix("ed25519:") {
        let sig: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(hex.get(i..i + 2).unwrap_or(""), 16))
            .collect::<Result<_, _>>()
            .map_err(|_| "rdza release: podpis ed25519 nie jest hex".to_string())?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rdza-release-verify-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
        let msg = dir.join("msg.bin");
        let sig_path = dir.join("sig.bin");
        fs::write(&msg, payload.as_bytes()).map_err(|e| e.to_string())?;
        fs::write(&sig_path, &sig).map_err(|e| e.to_string())?;
        let out = std::process::Command::new("openssl")
            .args(["pkeyutl", "-verify", "-pubin", "-inkey"])
            .arg(key_file)
            .arg("-rawin")
            .arg("-in")
            .arg(&msg)
            .arg("-sigfile")
            .arg(&sig_path)
            .output()
            .map_err(|e| format!("rdza release: openssl niedostępny ({e})"))?;
        let _ = fs::remove_dir_all(&dir);
        Ok(out.status.success())
    } else {
        let key = fs::read(key_file)
            .map_err(|e| format!("rdza release: klucz {}: {e}", key_file.display()))?;
        verify_signature(&release.signature, Some(&key), payload.as_bytes())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpdateAvailable(Release),
    UpToDate,
    NotInChannel,
}

/// Najwyższe wydanie widoczne w kanale użytkownika, nowsze od `current`.
pub fn check_update(
    releases: &[Release],
    channel: Channel,
    current: &str,
) -> Result<UpdateStatus, String> {
    let current = SemVer::parse(current)
        .ok_or_else(|| format!("rdza release: bieżąca wersja {current:?} nie jest semver"))?;
    let mut best: Option<(&Release, SemVer)> = None;
    let mut any_in_channel = false;
    for r in releases {
        // Prerelease w stable to błąd manifestu — nie pokazuj go nikomu.
        if r.channel == Channel::Stable && !r.semver()?.pre.is_empty() {
            continue;
        }
        if !channel.accepts(r.channel) {
            continue;
        }
        any_in_channel = true;
        let v = r.semver()?;
        if v > current && best.as_ref().map(|(_, bv)| v > *bv).unwrap_or(true) {
            best = Some((r, v));
        }
    }
    Ok(match best {
        Some((r, _)) => UpdateStatus::UpdateAvailable(r.clone()),
        None if any_in_channel => UpdateStatus::UpToDate,
        None => UpdateStatus::NotInChannel,
    })
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].clone())
        .or_else(|| {
            args.iter()
                .find_map(|a| a.strip_prefix(&format!("{name}=")).map(|s| s.to_string()))
        })
}

fn positional(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if matches!(
            a.as_str(),
            "--name" | "--version" | "--channel" | "--key-file" | "--current" | "--dir" | "-o"
        ) {
            i += 2;
        } else if a.starts_with('-') {
            i += 1;
        } else {
            out.push(a.clone());
            i += 1;
        }
    }
    out
}

const USAGE: &str = "usage: rdza release sign <PLIK> --version X [--name N] \
[--channel stable|beta|nightly] (--key-file K | --unsigned) [-o MANIFEST]\n\
       rdza release verify <MANIFEST> [--key-file K] [--require-signature] [--dir KATALOG]\n\
       rdza release check <MANIFEST> [--channel K] [--current X]";

/// `rdza release sign|verify|check`; `current_default` = wersja rdza.
pub fn release_command(args: &[String], current_default: &str) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    match sub {
        "sign" => {
            let file = positional(rest)
                .into_iter()
                .next()
                .ok_or_else(|| USAGE.to_string())?;
            let path = PathBuf::from(&file);
            let data = fs::read(&path).map_err(|e| format!("rdza release: {file}: {e}"))?;
            let version =
                opt(rest, "--version").ok_or("rdza release sign: --version X wymagane (semver)")?;
            let channel =
                Channel::parse(&opt(rest, "--channel").unwrap_or_else(|| "stable".into()))?;
            let mut release = Release {
                name: opt(rest, "--name").unwrap_or_else(|| {
                    path.file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "release".into())
                }),
                version,
                channel,
                file: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| file.clone()),
                size: data.len() as u64,
                sha256: sha256_hex(&data),
                signature: String::new(),
                created: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            };
            if channel == Channel::Stable && !release.semver()?.pre.is_empty() {
                return Err("rdza release: wersja prerelease nie może iść do kanału stable (użyj beta/nightly)".into());
            }
            match (
                opt(rest, "--key-file"),
                rest.iter().any(|a| a == "--unsigned"),
            ) {
                (Some(key), _) => sign_release(&mut release, Path::new(&key))?,
                (None, true) => {
                    eprintln!("rdza release: UWAGA manifest bez podpisu (--unsigned)")
                }
                (None, false) => {
                    return Err(
                        "rdza release sign: --key-file K wymagane (albo jawne --unsigned)".into(),
                    )
                }
            }
            let out = opt(rest, "-o").unwrap_or_else(|| format!("{}.release.rdza", release.file));
            fs::write(&out, release.to_rdza()).map_err(|e| e.to_string())?;
            println!(
                "release {} {} ({}) -> {out} sha256={} signature={}",
                release.name,
                release.version,
                release.channel.name(),
                release.sha256,
                if release.signature.is_empty() {
                    "brak"
                } else {
                    "tak"
                }
            );
            Ok(())
        }
        "verify" => {
            let manifest = positional(rest)
                .into_iter()
                .next()
                .ok_or_else(|| USAGE.to_string())?;
            if fs::metadata(&manifest)
                .map(|m| m.len() > 1024 * 1024)
                .unwrap_or(false)
            {
                return Err("rdza release: manifest exceeds the 1 MiB limit".into());
            }
            let text = fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
            let releases = parse_releases(&text)?;
            let dir = opt(rest, "--dir").map(PathBuf::from).unwrap_or_else(|| {
                Path::new(&manifest)
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("."))
            });
            let require = rest.iter().any(|a| a == "--require-signature");
            for release in &releases {
                let artifact = dir.join(&release.file);
                let data = fs::read(&artifact)
                    .map_err(|e| format!("rdza release: {}: {e}", artifact.display()))?;
                if data.len() as u64 != release.size || sha256_hex(&data) != release.sha256 {
                    return Err(format!(
                        "rdza release: SHA-256/rozmiar niezgodne dla {} {} ({})",
                        release.name, release.version, release.file
                    ));
                }
                if release.signature.is_empty() {
                    if require {
                        return Err(format!(
                            "rdza release: {} {} bez podpisu, a wymagany (--require-signature)",
                            release.name, release.version
                        ));
                    }
                    println!(
                        "[warn] {} {} sha256 OK, brak podpisu",
                        release.name, release.version
                    );
                } else if let Some(key) = opt(rest, "--key-file") {
                    if !verify_release_signature(release, Path::new(&key))? {
                        return Err(format!(
                            "rdza release: podpis NIEZGODNY dla {} {}",
                            release.name, release.version
                        ));
                    }
                    println!(
                        "[ok] {} {} ({}) sha256 i podpis OK",
                        release.name,
                        release.version,
                        release.channel.name()
                    );
                } else {
                    println!(
                        "[warn] {} {} sha256 OK; podpis obecny, ale bez --key-file niezweryfikowany",
                        release.name, release.version
                    );
                }
            }
            Ok(())
        }
        "check" => {
            let manifest = positional(rest)
                .into_iter()
                .next()
                .ok_or_else(|| USAGE.to_string())?;
            let text = fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
            let releases = parse_releases(&text)?;
            let channel =
                Channel::parse(&opt(rest, "--channel").unwrap_or_else(|| "stable".into()))?;
            let current = opt(rest, "--current").unwrap_or_else(|| current_default.to_string());
            match check_update(&releases, channel, &current)? {
                UpdateStatus::UpdateAvailable(r) => println!(
                    "status=update-available name={} current={} available={} channel={} file={} sha256={}",
                    r.name,
                    current,
                    r.version,
                    r.channel.name(),
                    r.file,
                    r.sha256
                ),
                UpdateStatus::UpToDate => {
                    println!("status=up-to-date current={current} channel={}", channel.name())
                }
                UpdateStatus::NotInChannel => println!(
                    "status=not-in-channel current={current} channel={}",
                    channel.name()
                ),
            }
            Ok(())
        }
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(version: &str, channel: Channel) -> Release {
        Release {
            name: "rdza".into(),
            version: version.into(),
            channel,
            file: "rdza.bin".into(),
            size: 3,
            sha256: sha256_hex(b"abc"),
            signature: String::new(),
            created: 1,
        }
    }

    #[test]
    fn channel_acceptance_and_update_pick() {
        let releases = vec![
            rel("0.8.0", Channel::Stable),
            rel("0.9.0-beta.1", Channel::Beta),
            rel("0.10.0-nightly.1", Channel::Nightly),
        ];
        // stable nie widzi beta/nightly
        match check_update(&releases, Channel::Stable, "0.7.0").unwrap() {
            UpdateStatus::UpdateAvailable(r) => assert_eq!(r.version, "0.8.0"),
            other => panic!("{other:?}"),
        }
        match check_update(&releases, Channel::Beta, "0.8.0").unwrap() {
            UpdateStatus::UpdateAvailable(r) => assert_eq!(r.version, "0.9.0-beta.1"),
            other => panic!("{other:?}"),
        }
        match check_update(&releases, Channel::Nightly, "0.9.0-beta.1").unwrap() {
            UpdateStatus::UpdateAvailable(r) => assert_eq!(r.version, "0.10.0-nightly.1"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            check_update(&releases, Channel::Stable, "0.8.0").unwrap(),
            UpdateStatus::UpToDate
        );
        assert_eq!(
            check_update(
                &[rel("1.0.0-beta.1", Channel::Beta)],
                Channel::Stable,
                "0.1.0"
            )
            .unwrap(),
            UpdateStatus::NotInChannel
        );
        // prerelease oznaczony stable jest ignorowany
        assert_eq!(
            check_update(
                &[rel("9.0.0-rc.1", Channel::Stable)],
                Channel::Nightly,
                "0.1.0"
            )
            .unwrap(),
            UpdateStatus::NotInChannel
        );
    }

    #[test]
    fn manifest_roundtrip_and_hmac_sign_verify() {
        let dir = std::env::temp_dir().join(format!("rdza-release-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let key = dir.join("key.bin");
        fs::write(&key, b"sekretny-klucz-testowy-1234").unwrap();
        let mut release = rel("0.8.0", Channel::Stable);
        sign_release(&mut release, &key).unwrap();
        assert!(verify_release_signature(&release, &key).unwrap());
        // Podmiana kanału/wersji łamie podpis (payload obejmuje metadane).
        let mut tampered = release.clone();
        tampered.channel = Channel::Nightly;
        assert!(!verify_release_signature(&tampered, &key).unwrap());
        let parsed = parse_releases(&release.to_rdza()).unwrap();
        assert_eq!(parsed, vec![release]);
        // Krótki klucz HMAC odrzucany.
        let short = dir.join("short.bin");
        fs::write(&short, b"krotki").unwrap();
        assert!(sign_release(&mut rel("0.8.0", Channel::Stable), &short).is_err());
    }

    #[test]
    fn sign_verify_check_commands() {
        let dir = std::env::temp_dir().join(format!("rdza-release-cmd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let artifact = dir.join("rdza.bin");
        fs::write(&artifact, b"binarka").unwrap();
        let key = dir.join("key.bin");
        fs::write(&key, b"sekretny-klucz-testowy-1234").unwrap();
        let manifest = dir.join("manifest.rdza");
        let args: Vec<String> = [
            "sign",
            artifact.to_str().unwrap(),
            "--version",
            "0.8.0",
            "--channel",
            "beta",
            "--key-file",
            key.to_str().unwrap(),
            "-o",
            manifest.to_str().unwrap(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        release_command(&args, "0.7.0").unwrap();
        let verify: Vec<String> = [
            "verify",
            manifest.to_str().unwrap(),
            "--key-file",
            key.to_str().unwrap(),
            "--require-signature",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        release_command(&verify, "0.7.0").unwrap();
        let check: Vec<String> = ["check", manifest.to_str().unwrap(), "--channel", "stable"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        release_command(&check, "0.7.0").unwrap(); // beta niewidoczna dla stable
                                                   // Podmiana artefaktu wykrywana przez SHA-256.
        fs::write(&artifact, b"podmieniona").unwrap();
        assert!(release_command(&verify, "0.7.0").is_err());
        // Bez klucza i bez --unsigned: błąd; prerelease do stable: błąd.
        let no_key: Vec<String> = ["sign", artifact.to_str().unwrap(), "--version", "0.8.0"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(release_command(&no_key, "0.7.0").is_err());
        let pre_stable: Vec<String> = [
            "sign",
            artifact.to_str().unwrap(),
            "--version",
            "0.8.0-rc.1",
            "--unsigned",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert!(release_command(&pre_stable, "0.7.0").is_err());
    }
}
