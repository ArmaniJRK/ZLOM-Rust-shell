//! RDZA 0.5.0 "polish" commands: snapshot, why, size, bundle, keyring,
//! network/license audit, graph, gc, apply, verify and the transaction
//! audit log.
//!
//! Concepts integrated from sibling projects (inventory 2026-12-30):
//! - consent model — nothing
//!   mutating happens without an explicit command, and destructive steps
//!   (restore/apply/gc/bundle import) ask for confirmation unless `-y`;
//!   telemetry allowlist — the audit log records only command name and
//!   package identifiers, never file contents, URLs with credentials,
//!   keys or other secrets.
//! - RDZA-manager `zlom/{protocol,security}`: Ed25519 keyring with trust
//!   levels and SHA-256 fingerprints, checksum-verified offline bundles.
//! - Python `iot_defense`/`iot_catalog`: defensive, own-system-only static
//!   exposure audit (services/daemons/ports), no probing of other hosts.
//! - ZLOM sandbox/audit: append-only audit log with 0600 permissions,
//!   maintainer-script environment whitelist and cwd restriction
//!   (enforced in `run_maintainer_script` in main.rs).
//!
//! Deliberately NOT integrated (see README): P2P LAN sharing (needs a
//! discovery/consent protocol design first), delta updates (needs server
//! support), reproducible builds (needs build-environment pinning),
//! IoT catalog code directly (Python, wrong domain),
//! ArmaniOS getit (concept only).

use crate::{
    append_history, cached_index, confirm, download, ensure_private_dir, fetch_index, installed,
    load_config, load_status, package_dir, read_manifest, remove_transaction, resolve_plan, root,
    save_config, save_status, sha256, spec_parse, status_path, sync_status, temp_dir,
    unpack_archive, valid_name, validate_archive, validate_registry_package, write_private_atomic,
    AptOpts, RegistryIndex, RegistryPackage, StatusEntry,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

// === PURE-BEGIN ===
// Pure, dependency-free logic (std only, plus the crate `sha256` helper).
// Kept extractable so it can be unit-tested with plain `rustc --test`
// when cargo is too old for the lockfile.

#[derive(Debug, Clone, PartialEq)]
pub struct PkgNode {
    pub name: String,
    pub version: String,
    pub manual: bool,
    /// Dependency names (requirements stripped).
    pub depends: Vec<String>,
    pub provides: Vec<String>,
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Resolve a dependency name to the installed package providing it.
fn provider_of<'a>(nodes: &'a [PkgNode], dep: &str) -> Option<&'a PkgNode> {
    nodes
        .iter()
        .find(|n| n.name == dep)
        .or_else(|| nodes.iter().find(|n| n.provides.iter().any(|p| p == dep)))
}

/// Packages that directly require `target` (by name or provides).
pub fn required_by(nodes: &[PkgNode], target: &str) -> Vec<String> {
    let mut out = Vec::new();
    for node in nodes {
        if node.name == target {
            continue;
        }
        let hit = node.depends.iter().any(|dep| {
            dep == target || provider_of(nodes, dep).map(|p| p.name.as_str()) == Some(target)
        });
        if hit {
            out.push(node.name.clone());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Shortest chain from a manually installed root down to `target`:
/// `[root, ..., target]` where each entry requires the next.
/// `None` when no manual root reaches it (orphan / not installed).
pub fn why_chain(nodes: &[PkgNode], target: &str) -> Option<Vec<String>> {
    if !nodes.iter().any(|n| n.name == target) {
        return None;
    }
    // BFS over reverse-dependency edges starting at manual roots.
    let mut parent: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for node in nodes.iter().filter(|n| n.manual) {
        parent.insert(node.name.clone(), None);
        queue.push_back(node.name.clone());
    }
    while let Some(name) = queue.pop_front() {
        if name == target {
            break;
        }
        let Some(node) = nodes.iter().find(|n| n.name == name) else {
            continue;
        };
        for dep in &node.depends {
            if let Some(provider) = provider_of(nodes, dep) {
                if !parent.contains_key(&provider.name) {
                    parent.insert(provider.name.clone(), Some(name.clone()));
                    queue.push_back(provider.name.clone());
                }
            }
        }
    }
    if !parent.contains_key(target) {
        return None;
    }
    let mut chain = vec![target.to_string()];
    let mut current = target.to_string();
    while let Some(Some(prev)) = parent.get(&current) {
        chain.push(prev.clone());
        current = prev.clone();
    }
    chain.reverse();
    Some(chain)
}

/// DOT export of the dependency graph (optionally the subgraph reachable
/// from `root_pkg`).
pub fn graph_dot(nodes: &[PkgNode], root_pkg: Option<&str>) -> String {
    let mut keep: BTreeSet<String> = BTreeSet::new();
    match root_pkg {
        Some(start) => {
            let mut stack = vec![start.to_string()];
            while let Some(name) = stack.pop() {
                if !keep.insert(name.clone()) {
                    continue;
                }
                if let Some(node) = nodes.iter().find(|n| n.name == name) {
                    for dep in &node.depends {
                        if let Some(provider) = provider_of(nodes, dep) {
                            stack.push(provider.name.clone());
                        }
                    }
                }
            }
        }
        None => keep.extend(nodes.iter().map(|n| n.name.clone())),
    }
    let mut out = String::from("digraph rdza {\n    rankdir=LR;\n");
    for node in nodes.iter().filter(|n| keep.contains(&n.name)) {
        let shape = if node.manual { "box" } else { "ellipse" };
        out.push_str(&format!(
            "    \"{}\" [label=\"{} {}\", shape={}];\n",
            node.name, node.name, node.version, shape
        ));
        for dep in &node.depends {
            if let Some(provider) = provider_of(nodes, dep) {
                if keep.contains(&provider.name) {
                    out.push_str(&format!(
                        "    \"{}\" -> \"{}\";\n",
                        node.name, provider.name
                    ));
                }
            }
        }
    }
    out.push_str("}\n");
    out
}

// --- minimal flat-block .rdza reader/writer (our own generated files) ---

pub fn rdza_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlatBlock {
    pub name: String,
    pub strings: BTreeMap<String, String>,
    pub bools: BTreeMap<String, bool>,
    pub lists: BTreeMap<String, Vec<String>>,
}

/// Parse flat blocks: `name { key = "v" flag = true items = ["a", "b"] }`.
/// Enough for snapshot metadata, keyring, bundle manifest and apply
/// profiles; nested blocks are flattened by name.
pub fn parse_flat_blocks(text: &str) -> Result<Vec<FlatBlock>, String> {
    let mut blocks = Vec::new();
    let mut current: Option<FlatBlock> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        if line == "}" {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            continue;
        }
        if let Some(name) = line.strip_suffix('{') {
            let name = name.trim();
            if !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                if let Some(block) = current.take() {
                    blocks.push(block);
                }
                current = Some(FlatBlock {
                    name: name.to_string(),
                    ..Default::default()
                });
                continue;
            }
        }
        let Some(block) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_string();
        let value = value.trim();
        if value == "true" || value == "false" {
            block.bools.insert(key, value == "true");
        } else if value.starts_with('[') {
            let inner = value.trim_start_matches('[').trim_end_matches(']');
            let items = extract_quoted(inner);
            block.lists.insert(key, items);
        } else if value.starts_with('"') {
            if let Some(item) = extract_quoted(value).into_iter().next() {
                block.strings.insert(key, item);
            }
        } else {
            block.strings.insert(key, value.to_string());
        }
    }
    if let Some(block) = current.take() {
        blocks.push(block);
    }
    Ok(blocks)
}

fn extract_quoted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut item = String::new();
        let mut escaped = false;
        for c in chars.by_ref() {
            if escaped {
                item.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                break;
            } else {
                item.push(c);
            }
        }
        out.push(item);
    }
    out
}

fn flat_block_text(
    name: &str,
    strings: &[(&str, &str)],
    bools: &[(&str, bool)],
    lists: &[(&str, &[String])],
) -> String {
    let mut out = format!("{name} {{\n");
    for (key, value) in strings {
        out.push_str(&format!("    {key} = \"{}\"\n", rdza_escape(value)));
    }
    for (key, value) in bools {
        out.push_str(&format!("    {key} = {value}\n"));
    }
    for (key, items) in lists {
        let joined = items
            .iter()
            .map(|item| format!("\"{}\"", rdza_escape(item)))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("    {key} = [{joined}]\n"));
    }
    out.push_str("}\n");
    out
}

// --- snapshot metadata ---

#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotMeta {
    pub name: String,
    pub created: u64,
    /// `name@version` identities, sorted.
    pub packages: Vec<String>,
}

pub fn snapshot_meta_text(meta: &SnapshotMeta) -> String {
    format!(
        "# RDZA snapshot metadata; status copy is status.rdza next to this file.\n{}",
        flat_block_text(
            "snapshot",
            &[
                ("name", &meta.name),
                ("created", &meta.created.to_string()),
                ("rdza", "0.5.0"),
            ],
            &[],
            &[("packages", &meta.packages)],
        )
    )
}

pub fn parse_snapshot_meta(text: &str) -> Result<SnapshotMeta, String> {
    let blocks = parse_flat_blocks(text)?;
    let block = blocks
        .iter()
        .find(|b| b.name == "snapshot")
        .ok_or("snapshot metadata: missing snapshot block")?;
    Ok(SnapshotMeta {
        name: block
            .strings
            .get("name")
            .cloned()
            .ok_or("snapshot metadata: missing name")?,
        created: block
            .strings
            .get("created")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        packages: block.lists.get("packages").cloned().unwrap_or_default(),
    })
}

/// Diff two installed sets (`name@version`): (to_install, to_remove,
/// version_changes as (name, from, to)).
#[allow(clippy::type_complexity)]
pub fn snapshot_diff(
    current: &BTreeSet<String>,
    target: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>, Vec<(String, String, String)>) {
    let split = |id: &str| -> (String, String) {
        match id.rsplit_once('@') {
            Some((name, version)) => (name.to_string(), version.to_string()),
            None => (id.to_string(), String::new()),
        }
    };
    let current_map: BTreeMap<String, String> = current.iter().map(|id| split(id)).collect();
    let target_map: BTreeMap<String, String> = target.iter().map(|id| split(id)).collect();
    let mut install = Vec::new();
    let mut changes = Vec::new();
    for (name, version) in &target_map {
        match current_map.get(name) {
            None => install.push(format!("{name}@{version}")),
            Some(have) if have != version => {
                changes.push((name.clone(), have.clone(), version.clone()))
            }
            _ => {}
        }
    }
    let remove: Vec<String> = current_map
        .keys()
        .filter(|name| !target_map.contains_key(*name))
        .cloned()
        .collect();
    (install, remove, changes)
}

// --- bundle manifest ---

#[derive(Debug, Clone, PartialEq)]
pub struct BundleEntry {
    pub name: String,
    pub version: String,
    pub file: String,
    pub sha256: String,
    pub manual: bool,
}

pub fn bundle_manifest_text(entries: &[BundleEntry], created: u64) -> String {
    let mut out = format!(
        "# RDZA offline bundle manifest; verify SHA-256 before installing.\n{}",
        flat_block_text(
            "bundle",
            &[("created", &created.to_string()), ("rdza", "0.5.0"),],
            &[],
            &[],
        )
    );
    for entry in entries {
        out.push_str(&flat_block_text(
            "package",
            &[
                ("name", &entry.name),
                ("version", &entry.version),
                ("file", &entry.file),
                ("sha256", &entry.sha256),
            ],
            &[("manual", entry.manual)],
            &[],
        ));
    }
    out
}

pub fn parse_bundle_manifest(text: &str) -> Result<Vec<BundleEntry>, String> {
    let blocks = parse_flat_blocks(text)?;
    if !blocks.iter().any(|b| b.name == "bundle") {
        return Err("bundle manifest: missing bundle block".into());
    }
    let mut entries = Vec::new();
    for block in blocks.iter().filter(|b| b.name == "package") {
        let get = |key: &str| -> Result<String, String> {
            block
                .strings
                .get(key)
                .cloned()
                .ok_or_else(|| format!("bundle manifest: package missing {key}"))
        };
        let entry = BundleEntry {
            name: get("name")?,
            version: get("version")?,
            file: get("file")?,
            sha256: get("sha256")?,
            manual: block.bools.get("manual").copied().unwrap_or(true),
        };
        // file/name/version trafiają do ścieżek odczytu i zapisu cache;
        // bez walidacji bundle z file="../../x" nadpisywał dowolny plik.
        let file_ok = !entry.file.is_empty()
            && entry.file.len() <= 255
            && !entry.file.contains(['/', '\\'])
            && entry.file != "."
            && entry.file != ".."
            && entry.file.ends_with(".tar.gz");
        let name_ok = !entry.name.is_empty()
            && entry.name.len() <= 64
            && entry
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        let version_ok = !entry.version.is_empty()
            && entry.version.len() <= 64
            && entry
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-+.".contains(&b))
            && !entry.version.contains("..");
        let sha_ok =
            entry.sha256.len() == 64 && entry.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        if !file_ok || !name_ok || !version_ok || !sha_ok {
            return Err(format!(
                "bundle manifest: invalid package entry '{}' '{}' file '{}'",
                entry.name, entry.version, entry.file
            ));
        }
        entries.push(entry);
    }
    if entries.is_empty() {
        return Err("bundle manifest: no packages".into());
    }
    Ok(entries)
}

/// Verify bundle entries against actual file hashes (file name -> sha256).
pub fn verify_bundle_entries(
    entries: &[BundleEntry],
    hashes: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut problems = Vec::new();
    for entry in entries {
        match hashes.get(&entry.file) {
            None => problems.push(format!("missing file {} for {}", entry.file, entry.name)),
            Some(actual) if !actual.eq_ignore_ascii_case(&entry.sha256) => problems.push(format!(
                "SHA-256 mismatch for {} ({}): manifest {}, actual {}",
                entry.name, entry.file, entry.sha256, actual
            )),
            _ => {}
        }
    }
    problems
}

// --- keyring ---

#[derive(Debug, Clone, PartialEq)]
pub struct KeyEntry {
    pub id: String,
    /// Base64 of the raw 32-byte Ed25519 public key.
    pub public_key: String,
    /// "full" or "marginal".
    pub trust: String,
}

/// SHA-256 fingerprint of the raw key bytes, grouped in 4-hex blocks.
pub fn key_fingerprint(key_bytes: &[u8]) -> String {
    let digest = sha256(key_bytes);
    digest
        .as_bytes()
        .chunks(4)
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn keyring_text(keys: &[KeyEntry]) -> String {
    let mut out = String::from("# RDZA Ed25519 keyring; trust = full | marginal.\n");
    for key in keys {
        out.push_str(&flat_block_text(
            "key",
            &[
                ("id", &key.id),
                ("public_key", &key.public_key),
                ("trust", &key.trust),
            ],
            &[],
            &[],
        ));
    }
    out
}

pub fn parse_keyring(text: &str) -> Result<Vec<KeyEntry>, String> {
    let blocks = parse_flat_blocks(text)?;
    let mut keys = Vec::new();
    for block in blocks.iter().filter(|b| b.name == "key") {
        let get = |key: &str| -> Result<String, String> {
            block
                .strings
                .get(key)
                .cloned()
                .ok_or_else(|| format!("keyring: key block missing {key}"))
        };
        let trust = get("trust").unwrap_or_else(|_| "marginal".into());
        if trust != "full" && trust != "marginal" {
            return Err(format!("keyring: invalid trust level '{trust}'"));
        }
        keys.push(KeyEntry {
            id: get("id")?,
            public_key: get("public_key")?,
            trust,
        });
    }
    Ok(keys)
}

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(B64_ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(B64_ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64_ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn b64_decode(text: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let value = |byte: u8| -> Result<u32, String> {
        B64_ALPHABET
            .iter()
            .position(|c| *c == byte)
            .map(|pos| pos as u32)
            .ok_or_else(|| "invalid base64".to_string())
    };
    let mut out = Vec::new();
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 {
            return Err("invalid base64 length".into());
        }
        let mut n: u32 = 0;
        let mut padding = 0;
        for i in 0..4 {
            n <<= 6;
            match chunk.get(i) {
                Some(b'=') | None => padding += 1,
                Some(byte) => n |= value(*byte)?,
            }
        }
        out.push((n >> 16) as u8);
        if padding < 2 {
            out.push((n >> 8) as u8);
        }
        if padding < 1 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

/// Accept a raw 32-byte key, base64 text, hex text, or an OpenSSH
/// `ssh-ed25519 AAAA... comment` line; return the raw 32 bytes.
pub fn parse_public_key_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() == 32 && std::str::from_utf8(bytes).is_err() {
        return Ok(bytes.to_vec());
    }
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    // OpenSSH public key line.
    if let Some(rest) = text.strip_prefix("ssh-ed25519 ") {
        let blob = rest.split_whitespace().next().unwrap_or("");
        let decoded = b64_decode(blob)?;
        // Ścisła struktura OpenSSH: len("ssh-ed25519") || typ ||
        // len(klucz)=32 || klucz. Wcześniej brano ostatnie 32 bajty
        // dowolnego blobu, co mogło zaufać innemu kluczowi niż widać.
        let read_len = |offset: usize| -> Option<usize> {
            decoded
                .get(offset..offset + 4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
        };
        let valid = read_len(0) == Some(11)
            && decoded.get(4..15) == Some(b"ssh-ed25519".as_slice())
            && read_len(15) == Some(32)
            && decoded.len() == 15 + 4 + 32;
        if !valid {
            return Err("invalid ssh-ed25519 public key blob".into());
        }
        return Ok(decoded[19..51].to_vec());
    }
    // Hex.
    if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut out = Vec::new();
        let raw = text.as_bytes();
        for pair in raw.chunks(2) {
            let byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or(""), 16)
                .map_err(|_| "invalid hex key".to_string())?;
            out.push(byte);
        }
        return Ok(out);
    }
    // Base64 (possibly wrapped / with a header line).
    let candidate: String = text
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    let decoded = b64_decode(candidate.trim())?;
    if decoded.len() == 32 {
        return Ok(decoded);
    }
    if decoded.len() == 51 && decoded.get(4..15) == Some(b"ssh-ed25519".as_slice()) {
        return Ok(decoded[19..51].to_vec());
    }
    Err(format!(
        "Ed25519 public key must decode to exactly 32 bytes (got {})",
        decoded.len()
    ))
}

// --- gc selection ---

#[derive(Debug, Clone, PartialEq)]
pub struct CacheFile {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

/// Decide which cached archives to remove: files not in `keep`, plus
/// duplicate-content copies (same hash) beyond the first kept copy.
/// Returns (remove, duplicate_groups as (hash, file names)).
pub fn gc_select(
    files: &[CacheFile],
    keep: &BTreeSet<String>,
) -> (Vec<String>, Vec<(String, Vec<String>)>) {
    let mut by_hash: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in files {
        if !file.sha256.is_empty() {
            by_hash
                .entry(file.sha256.clone())
                .or_default()
                .push(file.name.clone());
        }
    }
    let duplicates: Vec<(String, Vec<String>)> = by_hash
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .collect();
    let mut remove: BTreeSet<String> = BTreeSet::new();
    for file in files {
        if !keep.contains(&file.name) {
            remove.insert(file.name.clone());
        }
    }
    // Among kept duplicates keep only the first (sorted) copy.
    for (_, names) in &duplicates {
        let mut kept: Vec<&String> = names.iter().filter(|n| keep.contains(*n)).collect();
        kept.sort();
        for extra in kept.into_iter().skip(1) {
            remove.insert(extra.clone());
        }
    }
    (remove.into_iter().collect(), duplicates)
}

// --- apply profile diff ---

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApplyProfile {
    pub install: Vec<String>,
    pub remove: Vec<String>,
    pub hold: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApplyDiff {
    pub install: Vec<String>,
    pub remove: Vec<String>,
    pub hold: Vec<String>,
}

fn spec_satisfied(spec: &str, installed: &[(String, String)]) -> bool {
    let (name, req) = match spec.split_once('@') {
        Some((name, req)) => (name, req),
        None => (spec, "*"),
    };
    installed.iter().any(|(have_name, have_version)| {
        have_name == name
            && (req == "*"
                || req
                    .strip_prefix('=')
                    .map(|v| v == have_version)
                    .unwrap_or(true))
    })
}

/// Idempotent diff: only changes that are not already in effect.
pub fn apply_diff(
    profile: &ApplyProfile,
    installed: &[(String, String)],
    held: &BTreeSet<String>,
) -> ApplyDiff {
    ApplyDiff {
        install: profile
            .install
            .iter()
            .filter(|spec| !spec_satisfied(spec, installed))
            .cloned()
            .collect(),
        remove: profile
            .remove
            .iter()
            .filter(|name| {
                installed
                    .iter()
                    .any(|(have, _)| have.as_str() == name.as_str())
            })
            .cloned()
            .collect(),
        hold: profile
            .hold
            .iter()
            .filter(|name| {
                installed
                    .iter()
                    .any(|(have, _)| have.as_str() == name.as_str())
                    && !held.contains(*name)
            })
            .cloned()
            .collect(),
    }
}

pub fn parse_apply_profile(text: &str) -> Result<ApplyProfile, String> {
    let blocks = parse_flat_blocks(text)?;
    if let Some(block) = blocks.iter().find(|b| b.name == "packages") {
        return Ok(ApplyProfile {
            install: block.lists.get("install").cloned().unwrap_or_default(),
            remove: block.lists.get("remove").cloned().unwrap_or_default(),
            hold: block.lists.get("hold").cloned().unwrap_or_default(),
        });
    }
    // Legacy profile { packages = [...] } means install-only.
    if let Some(block) = blocks.iter().find(|b| b.name == "profile") {
        if let Some(packages) = block.lists.get("packages") {
            return Ok(ApplyProfile {
                install: packages.clone(),
                ..Default::default()
            });
        }
    }
    Err(
        "apply profile: missing packages { install = [...] remove = [...] hold = [...] } block"
            .into(),
    )
}

// --- audit log sanitizing (telemetry allowlist) ---

/// Only command name + package-like identifiers survive; URLs, paths,
/// keys and anything secret-looking are dropped or reduced to a basename.
pub fn audit_detail(cmd: &str, args: &[String]) -> String {
    let mut kept: Vec<String> = Vec::new();
    for arg in args {
        if arg.starts_with('-') {
            if arg == "-y" || arg == "--yes" || arg == "--dry-run" {
                kept.push(arg.clone());
            }
            continue;
        }
        if arg.contains("://") || arg.starts_with("git@") {
            kept.push("<url>".into());
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if ["token=", "password=", "secret=", "api_key=", "api-key="]
            .iter()
            .any(|needle| lower.contains(needle))
        {
            kept.push("<redacted>".into());
            continue;
        }
        if arg.contains('/') || arg.contains('\\') {
            let base = arg.rsplit(['/', '\\']).next().unwrap_or(arg);
            kept.push(base.to_string());
            continue;
        }
        // Long opaque tokens (base64 keys, signatures) never reach the log.
        if arg.len() > 48
            || (arg.len() >= 32
                && arg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'='))
        {
            kept.push("<redacted>".into());
            continue;
        }
        kept.push(arg.clone());
    }
    let _ = cmd;
    kept.join(" ")
}

pub fn is_mutating(cmd: &str) -> bool {
    matches!(
        cmd,
        "install"
            | "remove"
            | "uninstall"
            | "purge"
            | "autoremove"
            | "upgrade"
            | "update"
            | "refresh"
            | "hold"
            | "unhold"
            | "pin"
            | "snapshot"
            | "bundle"
            | "key"
            | "repo"
            | "apply"
            | "gc"
            | "cache-clean"
            | "autoclean"
            | "cache"
            | "profile"
            | "sync"
            | "lock"
            | "download"
            | "transport-tor"
            | "init"
            | "pack"
            | "crypto"
            | "build"
            | "clean"
            | "cola"
    )
}

// --- network exposure classification (iot_defense concept, static) ---

/// Known server binaries and their usual ports.
pub const KNOWN_SERVERS: &[(&str, u16)] = &[
    ("sshd", 22),
    ("telnetd", 23),
    ("ftpd", 21),
    ("vsftpd", 21),
    ("proftpd", 21),
    ("named", 53),
    ("bind9", 53),
    ("dhcpd", 67),
    ("nginx", 80),
    ("apache2", 80),
    ("httpd", 80),
    ("lighttpd", 80),
    ("caddy", 80),
    ("mysqld", 3306),
    ("mariadbd", 3306),
    ("postgres", 5432),
    ("redis-server", 6379),
    ("mongod", 27017),
    ("smbd", 445),
    ("nmbd", 137),
    ("cupsd", 631),
    ("snmpd", 161),
    ("docker", 2375),
    ("dockerd", 2375),
    ("containerd", 0),
    ("kubelet", 10250),
    ("mosquitto", 1883),
    ("syncthing", 8384),
    ("dropbear", 22),
];

/// Classify one tracked file path: Some((kind, port)) when it looks like
/// a service/daemon. Kinds: systemd-unit, systemd-socket, init-script,
/// server-binary.
pub fn classify_exposure(path: &str) -> Option<(&'static str, u16)> {
    let lower = path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if base.ends_with(".socket") {
        return Some(("systemd-socket", 0));
    }
    if base.ends_with(".service")
        && (lower.contains("systemd") || lower.contains("/system/") || lower.starts_with("lib/"))
    {
        return Some(("systemd-unit", 0));
    }
    if lower.contains("init.d/") || lower.contains("rc.d/") {
        return Some(("init-script", 0));
    }
    for (name, port) in KNOWN_SERVERS {
        if base == *name {
            return Some(("server-binary", *port));
        }
    }
    None
}
// === PURE-END ===

// ===== command layer (crate integration) =====

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn cache_dir() -> PathBuf {
    root().join("cache")
}

/// Append one line to ~/.rdza/audit.log (0600 on Unix). Allowlist only:
/// timestamp, command, sanitized identifiers — no contents or secrets.
pub fn append_audit(cmd: &str, args: &[String]) {
    let _ = ensure_private_dir(&root());
    let path = root().join("audit.log");
    if fs::symlink_metadata(&path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
    {
        return;
    }
    let detail = audit_detail(cmd, args);
    let line = if detail.is_empty() {
        format!("{}\t{}\n", now_secs(), cmd)
    } else {
        format!("{}\t{}\t{}\n", now_secs(), cmd, detail)
    };
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if let Ok(mut file) = options.open(&path) {
        let _ = file.write_all(line.as_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
    }
}

pub fn history_command() -> Result<(), String> {
    let audit = root().join("audit.log");
    let legacy = root().join("history.log");
    let mut shown = false;
    if audit.exists() {
        print!("{}", fs::read_to_string(&audit).map_err(|e| e.to_string())?);
        shown = true;
    }
    if legacy.exists() {
        if shown {
            println!("# legacy history.log");
        }
        print!(
            "{}",
            fs::read_to_string(&legacy).map_err(|e| e.to_string())?
        );
        shown = true;
    }
    if !shown {
        println!("No RDZA history yet.");
    }
    Ok(())
}

pub(crate) fn installed_nodes() -> Vec<PkgNode> {
    let _ = sync_status(&[], &[]);
    load_status()
        .into_iter()
        .filter(|e| e.state == "installed")
        .map(|e| PkgNode {
            name: e.name,
            version: e.version,
            manual: e.manual,
            depends: e.depends.iter().map(|d| spec_parse(d).0).collect(),
            provides: e.provides.iter().map(|p| spec_parse(p).0).collect(),
        })
        .collect()
}

fn yes_flag(args: &[String]) -> (bool, Vec<String>) {
    let yes = args.iter().any(|a| a == "-y" || a == "--yes");
    let rest = args
        .iter()
        .filter(|a| *a != "-y" && *a != "--yes")
        .cloned()
        .collect();
    (yes, rest)
}

fn confirm_yes(yes: bool, question: &str) -> bool {
    let opts = AptOpts {
        yes,
        ..Default::default()
    };
    confirm(&opts, question)
}

// --- snapshot ---

fn snapshots_dir() -> PathBuf {
    root().join("snapshots")
}

fn snapshot_name_ok(name: &str) -> bool {
    valid_name(name)
        || (name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
            && !name.contains(".."))
}

fn read_status_file(path: &Path) -> Vec<StatusEntry> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(doc) = crate::format::parse(&text) else {
        return Vec::new();
    };
    doc.blocks_named("package")
        .map(|block| StatusEntry {
            name: block.get_str("name").unwrap_or_default().to_string(),
            version: block.get_str("version").unwrap_or_default().to_string(),
            state: block.get_str("state").unwrap_or("installed").to_string(),
            manual: block.get_bool("manual").unwrap_or(true),
            hold: block.get_bool("hold").unwrap_or(false),
            pin: block.get_str("pin").unwrap_or_default().to_string(),
            depends: block.get_string_list("depends").unwrap_or_default(),
            provides: block.get_string_list("provides").unwrap_or_default(),
            files: block.get_string_list("files").unwrap_or_default(),
            conffiles: block.get_string_list("conffiles").unwrap_or_default(),
            sha256: block.get_str("sha256").unwrap_or_default().to_string(),
        })
        .filter(|entry| !entry.name.is_empty())
        .collect()
}

pub fn snapshot_command(args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("list");
    match action {
        "create" => {
            sync_status(&[], &[])?;
            let name = args
                .get(1)
                .cloned()
                .unwrap_or_else(|| format!("gen-{}", now_secs()));
            if !snapshot_name_ok(&name) {
                return Err(format!("invalid snapshot name: {name}"));
            }
            let dir = snapshots_dir().join(&name);
            if dir.exists() {
                return Err(format!("snapshot already exists: {name}"));
            }
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let status = status_path();
            if status.exists() {
                fs::copy(&status, dir.join("status.rdza")).map_err(|e| e.to_string())?;
            } else {
                fs::write(dir.join("status.rdza"), "").map_err(|e| e.to_string())?;
            }
            let mut packages: Vec<String> = load_status()
                .iter()
                .filter(|e| e.state == "installed")
                .map(|e| format!("{}@{}", e.name, e.version))
                .collect();
            packages.sort();
            let meta = SnapshotMeta {
                name: name.clone(),
                created: now_secs(),
                packages: packages.clone(),
            };
            fs::write(dir.join("snapshot.rdza"), snapshot_meta_text(&meta))
                .map_err(|e| e.to_string())?;
            println!(
                "Snapshot '{name}' created ({} package(s)) in {}",
                packages.len(),
                dir.display()
            );
            Ok(())
        }
        "list" | "ls" => {
            let dir = snapshots_dir();
            if !dir.exists() {
                println!("No snapshots. Create one: rdza snapshot create [NAME]");
                return Ok(());
            }
            let mut rows = Vec::new();
            for entry in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
                let meta_path = entry.path().join("snapshot.rdza");
                if let Ok(text) = fs::read_to_string(&meta_path) {
                    if let Ok(meta) = parse_snapshot_meta(&text) {
                        rows.push(meta);
                    }
                }
            }
            rows.sort_by_key(|m| m.created);
            if rows.is_empty() {
                println!("No snapshots. Create one: rdza snapshot create [NAME]");
            }
            for meta in rows {
                println!(
                    "{}  created={}  {} package(s)",
                    meta.name,
                    meta.created,
                    meta.packages.len()
                );
            }
            Ok(())
        }
        "delete" | "remove" | "rm" => {
            let name = args
                .get(1)
                .ok_or("usage: rdza snapshot delete <NAME>")?;
            if !snapshot_name_ok(name) {
                return Err(format!("invalid snapshot name: {name}"));
            }
            let dir = snapshots_dir().join(name);
            match fs::symlink_metadata(&dir) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(format!(
                        "refusing to delete snapshot {name}: directory is a symlink"
                    ));
                }
                Ok(_) => {}
                Err(_) => return Err(format!("snapshot not found: {name}")),
            }
            fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
            println!("Snapshot '{name}' deleted.");
            Ok(())
        }
        "restore" => snapshot_restore(&args[1..]),
        other => Err(format!(
            "unknown snapshot action '{other}' (available: create [NAME], list, restore <NAME> [-y], delete <NAME>)"
        )),
    }
}

fn snapshot_restore(args: &[String]) -> Result<(), String> {
    let (yes, rest) = yes_flag(args);
    let name = rest
        .first()
        .ok_or("usage: rdza snapshot restore <NAME> [-y]")?;
    if !snapshot_name_ok(name) {
        return Err(format!("invalid snapshot name: {name}"));
    }
    let dir = snapshots_dir().join(name);
    let snapshot_status = dir.join("status.rdza");
    if !snapshot_status.exists() {
        return Err(format!("snapshot not found: {name}"));
    }
    sync_status(&[], &[])?;
    let current: BTreeSet<String> = load_status()
        .iter()
        .filter(|e| e.state == "installed")
        .map(|e| format!("{}@{}", e.name, e.version))
        .collect();
    let target_entries = read_status_file(&snapshot_status);
    // Nazwy/wersje ze snapshotu trafiają do package_dir i remove_dir_all;
    // spreparowany status nie może wskazywać poza packages/.
    for entry in &target_entries {
        if !valid_name(&entry.name)
            || entry.version.is_empty()
            || entry.version.len() > 64
            || !entry
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-+.".contains(&b))
            || entry.version.contains("..")
        {
            return Err(format!(
                "snapshot contains invalid package identity '{}@{}'; refusing restore",
                entry.name, entry.version
            ));
        }
    }
    let target: BTreeSet<String> = target_entries
        .iter()
        .filter(|e| e.state == "installed")
        .map(|e| format!("{}@{}", e.name, e.version))
        .collect();
    let (install, remove, changes) = snapshot_diff(&current, &target);
    println!("Restore snapshot '{name}' diff:");
    for id in &install {
        println!("  + {id}");
    }
    for (pkg, from, to) in &changes {
        println!("  ~ {pkg} {from} -> {to}");
    }
    for pkg in &remove {
        println!("  - {pkg}");
    }
    if install.is_empty() && remove.is_empty() && changes.is_empty() {
        // Still restore manual/hold/pin flags from the snapshot status.
        println!("  (installed set already matches; flags will be restored)");
    }
    // Preflight: every needed package must be obtainable offline from
    // cache / already-installed version dir, or from the index.
    let mut needed: Vec<(String, String)> = install.iter().map(|id| spec_parse(id)).collect();
    for (pkg, _from, to) in &changes {
        needed.push((pkg.clone(), to.clone()));
    }
    let index = cached_index().or_else(|| fetch_index().ok());
    let mut releases: Vec<RegistryPackage> = Vec::new();
    let mut missing = Vec::new();
    for (pkg, version) in &needed {
        if package_dir(pkg, version).exists() {
            continue;
        }
        let cache_file = cache_dir().join(format!("{pkg}-{version}.tar.gz"));
        let from_index = index.as_ref().and_then(|idx| {
            idx.packages
                .iter()
                .find(|p| &p.name == pkg && &p.version == version)
                .cloned()
        });
        match (cache_file.exists(), from_index) {
            (true, Some(release)) => releases.push(release),
            (true, None) => {
                let bytes = fs::read(&cache_file).map_err(|e| e.to_string())?;
                releases.push(RegistryPackage {
                    name: pkg.clone(),
                    version: version.clone(),
                    sha256: sha256(&bytes),
                    ..Default::default()
                });
            }
            (false, Some(release)) if !release.url.is_empty() => releases.push(release),
            _ => missing.push(format!("{pkg}@{version}")),
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "cannot restore: no cached archive or index entry for: {}\nFetch them first (rdza download <PKG>) or import a bundle; nothing changed.",
            missing.join(", ")
        ));
    }
    if !confirm_yes(yes, &format!("Restore snapshot '{name}'?")) {
        println!("Aborted.");
        return Ok(());
    }
    // Rollback journal entry: kept on failure for manual review.
    let journal = root().join("journal.rdza");
    let _ = fs::write(
        &journal,
        format!(
            "transaction {{\n    action = \"snapshot-restore\"\n    snapshot = \"{}\"\n    started = \"{}\"\n    before = [{}]\n    target = [{}]\n}}\n",
            rdza_escape(name),
            now_secs(),
            current
                .iter()
                .map(|id| format!("\"{id}\""))
                .collect::<Vec<_>>()
                .join(", "),
            target
                .iter()
                .map(|id| format!("\"{id}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let result = (|| -> Result<(), String> {
        // Install missing / changed versions first (offline from cache
        // when present; install_registry_release verifies SHA-256).
        let install_index = RegistryIndex {
            packages: releases.clone(),
        };
        for release in &releases {
            crate::install_registry_release(release, &mut BTreeSet::new(), &install_index)?;
        }
        // Drop other versions of changed packages, then extra packages.
        for (pkg, from, _to) in &changes {
            let old = package_dir(pkg, from);
            if old.exists() {
                fs::remove_dir_all(&old).map_err(|e| e.to_string())?;
            }
        }
        for pkg in &remove {
            remove_transaction(pkg)?;
        }
        // Restore status (manual/hold/pin), then resync file lists.
        fs::copy(&snapshot_status, status_path()).map_err(|e| e.to_string())?;
        sync_status(&[], &[])?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            let _ = fs::remove_file(&journal);
            let _ = append_history("snapshot-restore", std::slice::from_ref(name));
            println!("Snapshot '{name}' restored.");
            Ok(())
        }
        Err(error) => Err(format!(
            "{error}\nSnapshot restore incomplete; journal kept at {} for manual review.",
            journal.display()
        )),
    }
}

// --- why / size / graph ---

pub fn why_command(args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: rdza why <PACKAGE>")?;
    let nodes = installed_nodes();
    let Some(node) = nodes.iter().find(|n| &n.name == name) else {
        println!("{name} is not installed.");
        if let Some(index) = cached_index() {
            let owners: Vec<String> = index
                .packages
                .iter()
                .filter(|p| p.depends.contains_key(name.as_str()))
                .map(|p| format!("{} {}", p.name, p.version))
                .collect();
            if !owners.is_empty() {
                println!(
                    "In the cached index it is required by: {}",
                    owners.join(", ")
                );
            }
        }
        return Ok(());
    };
    if node.manual {
        println!("{name} {} was installed manually.", node.version);
    }
    match why_chain(&nodes, name) {
        Some(chain) if chain.len() > 1 => {
            println!("Required via: {}", chain.join(" -> "));
        }
        Some(_) => {}
        None => {
            if !node.manual {
                println!(
                    "{name} {} is automatic but no manual package requires it (orphan; rdza autoremove would remove it).",
                    node.version
                );
            }
        }
    }
    let owners = required_by(&nodes, name);
    if !owners.is_empty() {
        println!("Directly required by: {}", owners.join(", "));
    }
    Ok(())
}

pub fn size_command(args: &[String]) -> Result<(), String> {
    let _ = sync_status(&[], &[]);
    let entries: Vec<StatusEntry> = load_status()
        .into_iter()
        .filter(|e| e.state == "installed")
        .collect();
    let mut rows: Vec<(String, String, u64, usize)> = Vec::new();
    for entry in &entries {
        if let Some(only) = args.first() {
            if &entry.name != only {
                continue;
            }
        }
        let base = package_dir(&entry.name, &entry.version);
        let mut files = entry.files.clone();
        if files.is_empty() {
            crate::walk_files(&base, &base, &mut files);
        }
        let mut total = 0u64;
        let mut sized: Vec<(u64, String)> = Vec::new();
        for file in &files {
            if let Ok(meta) = fs::metadata(base.join(file)) {
                total += meta.len();
                sized.push((meta.len(), file.clone()));
            }
        }
        rows.push((
            entry.name.clone(),
            entry.version.clone(),
            total,
            files.len(),
        ));
        if !args.is_empty() {
            sized.sort_by_key(|a| std::cmp::Reverse(a.0));
            println!("Largest files in {} {}:", entry.name, entry.version);
            for (size, file) in sized.iter().take(10) {
                println!("  {:>10}  {file}", human_size(*size));
            }
        }
    }
    if rows.is_empty() {
        return Err(match args.first() {
            Some(name) => format!("package not installed: {name}"),
            None => "no packages installed".into(),
        });
    }
    rows.sort_by_key(|a| std::cmp::Reverse(a.2));
    let total: u64 = rows.iter().map(|r| r.2).sum();
    for (name, version, size, count) in &rows {
        println!(
            "{:>10}  {name} {version} ({count} files)",
            human_size(*size)
        );
    }
    println!(
        "{:>10}  total ({} package(s))",
        human_size(total),
        rows.len()
    );
    Ok(())
}

pub fn graph_command(args: &[String]) -> Result<(), String> {
    let dot = args.iter().any(|a| a == "--dot");
    let root_pkg = args.iter().find(|a| !a.starts_with('-')).cloned();
    let mut nodes = installed_nodes();
    if let Some(name) = &root_pkg {
        if !nodes.iter().any(|n| &n.name == name) {
            // Fall back to the cached index graph.
            let index = cached_index()
                .ok_or_else(|| format!("{name} is not installed and no cached index"))?;
            nodes = index
                .packages
                .iter()
                .map(|p| PkgNode {
                    name: p.name.clone(),
                    version: p.version.clone(),
                    manual: &p.name == name,
                    depends: p.depends.keys().cloned().collect(),
                    provides: p.provides.iter().map(|v| spec_parse(v).0).collect(),
                })
                .collect();
            if !nodes.iter().any(|n| &n.name == name) {
                return Err(format!("package not found installed or in index: {name}"));
            }
        }
    }
    if dot {
        print!("{}", graph_dot(&nodes, root_pkg.as_deref()));
        return Ok(());
    }
    match &root_pkg {
        Some(name) => {
            fn print_tree(
                nodes: &[PkgNode],
                name: &str,
                prefix: &str,
                seen: &mut BTreeSet<String>,
            ) {
                let Some(node) = nodes.iter().find(|n| n.name == name) else {
                    println!("{prefix}{name} (missing)");
                    return;
                };
                println!("{prefix}{} {}", node.name, node.version);
                if !seen.insert(name.to_string()) {
                    return;
                }
                for dep in &node.depends {
                    let child = provider_of(nodes, dep)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| dep.clone());
                    print_tree(nodes, &child, &format!("{prefix}  "), seen);
                }
            }
            print_tree(&nodes, name, "", &mut BTreeSet::new());
        }
        None => {
            for node in &nodes {
                if node.depends.is_empty() {
                    println!("{} {}", node.name, node.version);
                } else {
                    println!(
                        "{} {} -> {}",
                        node.name,
                        node.version,
                        node.depends.join(", ")
                    );
                }
            }
        }
    }
    Ok(())
}

// --- bundle (offline sneakernet) ---

#[derive(serde::Deserialize)]
struct BundleIndexWire {
    packages: Vec<RegistryPackage>,
}

pub fn bundle_command(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("export") => bundle_export(&args[1..]),
        Some("import") => bundle_import(&args[1..]),
        _ => Err(
            "usage: rdza bundle export <FILE.tar.gz> [PACKAGE...] | rdza bundle import <FILE> [-y]"
                .into(),
        ),
    }
}

fn bundle_export(args: &[String]) -> Result<(), String> {
    let output = args
        .first()
        .ok_or("usage: rdza bundle export <FILE.tar.gz> [PACKAGE...]")?;
    let requested: Vec<String> = args[1..].to_vec();
    let _ = sync_status(&[], &[]);
    let status = load_status();
    let manual_of = |name: &str| {
        status
            .iter()
            .find(|e| e.name == name)
            .map(|e| e.manual)
            .unwrap_or(true)
    };
    let index = cached_index().or_else(|| fetch_index().ok());
    // Resolve the package set: requested (+dependencies) or all installed.
    let mut wanted: BTreeMap<String, String> = BTreeMap::new(); // name -> version or ""
    if requested.is_empty() {
        for (name, version, _, _) in installed().map_err(|e| e.to_string())? {
            wanted.insert(name, version);
        }
        if wanted.is_empty() {
            return Err("nothing installed and no packages given".into());
        }
    } else if let Some(idx) = &index {
        let opts = AptOpts {
            no_recommends: true,
            ..Default::default()
        };
        for release in resolve_plan(idx, &requested, &opts)? {
            wanted.insert(release.name, release.version);
        }
    } else {
        for spec in &requested {
            let (name, req) = spec_parse(spec);
            wanted.insert(name, req.trim_start_matches('=').to_string());
        }
    }
    // Ensure archives are in cache (download only when index gives a URL).
    fs::create_dir_all(cache_dir()).map_err(|e| e.to_string())?;
    let mut entries: Vec<BundleEntry> = Vec::new();
    let mut slice: Vec<RegistryPackage> = Vec::new();
    for (name, version) in &wanted {
        let release = index.as_ref().and_then(|idx| {
            idx.packages
                .iter()
                .filter(|p| {
                    &p.name == name
                        && (version.is_empty() || &p.version == version || version == "*")
                })
                .max_by(|a, b| a.version.cmp(&b.version))
                .cloned()
        });
        let version = release
            .as_ref()
            .map(|r| r.version.clone())
            .unwrap_or_else(|| version.clone());
        if version.is_empty() || version == "*" {
            return Err(format!(
                "cannot determine version for {name}; run rdza update or give {name}@VERSION"
            ));
        }
        let file = format!("{name}-{version}.tar.gz");
        let cache_file = cache_dir().join(&file);
        if !cache_file.exists() {
            match &release {
                Some(release) if !release.url.is_empty() => {
                    let bytes = download(&release.url)?;
                    if release.sha256.len() == 64 && sha256(&bytes) != release.sha256.to_ascii_lowercase() {
                        return Err(format!("SHA-256 verification failed for {name} {version}"));
                    }
                    fs::write(&cache_file, &bytes).map_err(|e| e.to_string())?;
                }
                _ => {
                    return Err(format!(
                        "no cached archive for {name} {version} and no index URL; run rdza download {name} first"
                    ))
                }
            }
        }
        let bytes = fs::read(&cache_file).map_err(|e| e.to_string())?;
        let digest = sha256(&bytes);
        if let Some(release) = &release {
            if release.sha256.len() == 64 && digest != release.sha256.to_ascii_lowercase() {
                return Err(format!(
                    "cached archive {file} does not match index SHA-256; refusing to bundle"
                ));
            }
        }
        entries.push(BundleEntry {
            name: name.clone(),
            version: version.clone(),
            file,
            sha256: digest.clone(),
            manual: manual_of(name),
        });
        slice.push(release.unwrap_or(RegistryPackage {
            name: name.clone(),
            version,
            sha256: digest,
            ..Default::default()
        }));
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    slice.sort_by(|a, b| a.name.cmp(&b.name));
    let manifest = bundle_manifest_text(&entries, now_secs());
    let index_json = serde_json::to_string_pretty(&serde_json::json!({ "packages": slice }))
        .map_err(|e| e.to_string())?;
    // Build the .tar.gz: manifest.rdza + index.json + archives/.
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut append = |path: &str, bytes: &[u8]| -> Result<(), String> {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, path, bytes)
            .map_err(|e| e.to_string())
    };
    append("manifest.rdza", manifest.as_bytes())?;
    append("index.json", index_json.as_bytes())?;
    for entry in &entries {
        let bytes = fs::read(cache_dir().join(&entry.file)).map_err(|e| e.to_string())?;
        append(&format!("archives/{}", entry.file), &bytes)?;
    }
    let encoder = builder.into_inner().map_err(|e| e.to_string())?;
    let bytes = encoder.finish().map_err(|e| e.to_string())?;
    fs::write(output, &bytes).map_err(|e| format!("cannot write {output}: {e}"))?;
    println!(
        "Bundle written: {output} ({} package(s), {}, sha256 {})",
        entries.len(),
        human_size(bytes.len() as u64),
        sha256(&bytes)
    );
    for entry in &entries {
        println!("  {} {}", entry.name, entry.version);
    }
    Ok(())
}

fn bundle_import(args: &[String]) -> Result<(), String> {
    let (yes, rest) = yes_flag(args);
    let path = rest
        .first()
        .ok_or("usage: rdza bundle import <FILE.tar.gz> [-y]")?;
    let metadata = fs::metadata(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    if metadata.len() > 512 * 1024 * 1024 {
        return Err("bundle exceeds the size limit".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    validate_archive(&bytes)?;
    let temp = temp_dir("bundle");
    let _ = fs::remove_dir_all(&temp);
    unpack_archive(&bytes, &temp)?;
    let result = (|| -> Result<(), String> {
        let manifest_text = fs::read_to_string(temp.join("manifest.rdza"))
            .map_err(|_| "bundle has no manifest.rdza".to_string())?;
        let entries = parse_bundle_manifest(&manifest_text)?;
        // Verify every checksum before touching the installed set.
        let mut hashes = BTreeMap::new();
        for entry in &entries {
            let archive = temp.join("archives").join(&entry.file);
            if let Ok(data) = fs::read(&archive) {
                hashes.insert(entry.file.clone(), sha256(&data));
            }
        }
        let problems = verify_bundle_entries(&entries, &hashes);
        if !problems.is_empty() {
            return Err(format!(
                "bundle verification failed; nothing installed:\n  - {}",
                problems.join("\n  - ")
            ));
        }
        // Index slice must agree with the manifest.
        let mut slice: Vec<RegistryPackage> = Vec::new();
        if let Ok(text) = fs::read_to_string(temp.join("index.json")) {
            let wire: BundleIndexWire = serde_json::from_str(&text)
                .map_err(|e| format!("invalid bundle index.json: {e}"))?;
            for release in &wire.packages {
                if let Some(entry) = entries
                    .iter()
                    .find(|e| e.name == release.name && e.version == release.version)
                {
                    if release.sha256.len() == 64
                        && !release.sha256.eq_ignore_ascii_case(&entry.sha256)
                    {
                        return Err(format!(
                            "bundle index/manifest SHA-256 disagree for {} {}; nothing installed",
                            release.name, release.version
                        ));
                    }
                }
            }
            for release in &wire.packages {
                validate_registry_package(release)?;
            }
            slice = wire.packages;
        }
        for entry in &entries {
            if !slice
                .iter()
                .any(|p| p.name == entry.name && p.version == entry.version)
            {
                slice.push(RegistryPackage {
                    name: entry.name.clone(),
                    version: entry.version.clone(),
                    sha256: entry.sha256.clone(),
                    ..Default::default()
                });
            }
        }
        println!("Bundle: {} package(s), checksums verified:", entries.len());
        for entry in &entries {
            let mark = if package_dir(&entry.name, &entry.version).exists() {
                "="
            } else {
                "+"
            };
            println!("  {mark} {} {}", entry.name, entry.version);
        }
        if !confirm_yes(yes, "Install from bundle (offline)?") {
            println!("Aborted.");
            return Ok(());
        }
        // Stage archives into cache, then install fully offline.
        fs::create_dir_all(cache_dir()).map_err(|e| e.to_string())?;
        for entry in &entries {
            fs::copy(
                temp.join("archives").join(&entry.file),
                cache_dir().join(&entry.file),
            )
            .map_err(|e| e.to_string())?;
        }
        let index = RegistryIndex { packages: slice };
        let requests: Vec<String> = entries
            .iter()
            .map(|e| format!("{}@={}", e.name, e.version))
            .collect();
        let opts = AptOpts {
            no_recommends: true,
            ..Default::default()
        };
        let plan =
            resolve_plan(&index, &requests, &opts).unwrap_or_else(|_| index.packages.clone());
        crate::install_transaction(|| {
            for release in &plan {
                crate::install_registry_release(release, &mut BTreeSet::new(), &index)?;
            }
            Ok(())
        })?;
        let manual: Vec<String> = entries
            .iter()
            .filter(|e| e.manual)
            .map(|e| e.name.clone())
            .collect();
        let auto: Vec<String> = entries
            .iter()
            .filter(|e| !e.manual)
            .map(|e| e.name.clone())
            .collect();
        sync_status(&manual, &auto)?;
        println!("Bundle imported (offline).");
        Ok(())
    })();
    let _ = fs::remove_dir_all(&temp);
    result
}

// --- keyring ---

fn keyring_path() -> PathBuf {
    root().join("keyring.rdza")
}

pub fn load_keyring() -> Vec<KeyEntry> {
    let path = keyring_path();
    if fs::metadata(&path)
        .map(|meta| meta.len() > 1024 * 1024)
        .unwrap_or(false)
    {
        eprintln!("rdza: warning: keyring exceeds the 1 MiB limit; ignoring it");
        return Vec::new();
    }
    fs::read_to_string(&path)
        .ok()
        .and_then(|text| parse_keyring(&text).ok())
        .unwrap_or_default()
}

fn save_keyring(keys: &[KeyEntry]) -> Result<(), String> {
    ensure_private_dir(&root())?;
    write_private_atomic(&keyring_path(), keyring_text(keys).as_bytes())
}

/// Look up a signing key for index verification: (base64, trust).
pub fn keyring_lookup(id: &str) -> Option<(String, String)> {
    load_keyring()
        .into_iter()
        .find(|k| k.id == id)
        .map(|k| (k.public_key, k.trust))
}

pub fn key_command_polish(args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("list");
    match action {
        "list" | "ls" => {
            let keys = load_keyring();
            let mut shown = BTreeSet::new();
            for key in &keys {
                let fingerprint = b64_decode(&key.public_key)
                    .map(|bytes| key_fingerprint(&bytes))
                    .unwrap_or_else(|_| "<invalid>".into());
                println!("{}  trust={}  SHA256 {}", key.id, key.trust, fingerprint);
                shown.insert(key.id.clone());
            }
            // Legacy trusted_keys from config.rdza still work.
            if let Ok(config) = load_config() {
                if let Some(block) = config.block("trusted_keys") {
                    for assignment in &block.assignments {
                        if !shown.contains(&assignment.key) {
                            let fingerprint = assignment
                                .value
                                .as_str()
                                .and_then(|v| b64_decode(v).ok())
                                .map(|bytes| key_fingerprint(&bytes))
                                .unwrap_or_else(|| "<invalid>".into());
                            println!(
                                "{}  trust=full (legacy config)  SHA256 {}",
                                assignment.key, fingerprint
                            );
                        }
                    }
                }
            }
            if keys.is_empty() {
                println!("Keyring is empty. Add: rdza key add <FILE.pub> [--trust full|marginal] [--id ID]");
            }
            Ok(())
        }
        "add" => {
            let mut trust = "marginal".to_string();
            let mut id: Option<String> = None;
            let mut positional: Vec<String> = Vec::new();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--trust" => {
                        i += 1;
                        trust = args.get(i).ok_or("--trust requires full|marginal")?.clone();
                    }
                    "--id" => {
                        i += 1;
                        id = Some(args.get(i).ok_or("--id requires an id")?.clone());
                    }
                    other if other.starts_with("--trust=") => {
                        trust = other["--trust=".len()..].to_string();
                    }
                    other if other.starts_with("--id=") => {
                        id = Some(other["--id=".len()..].to_string());
                    }
                    other => positional.push(other.to_string()),
                }
                i += 1;
            }
            if trust != "full" && trust != "marginal" {
                return Err("trust must be full or marginal".into());
            }
            // Legacy form: rdza key add <KEY_ID> <BASE64_PUBLIC_KEY>
            let (key_id, key_bytes) = if positional.len() == 2
                && !Path::new(&positional[0]).exists()
                && b64_decode(&positional[1]).map(|b| b.len()) == Ok(32)
            {
                (positional[0].clone(), b64_decode(&positional[1])?)
            } else {
                let file = positional
                    .first()
                    .ok_or("usage: rdza key add <FILE.pub> [--trust full|marginal] [--id ID]")?;
                if fs::metadata(file)
                    .map(|meta| meta.len() > 64 * 1024)
                    .unwrap_or(false)
                {
                    return Err(format!("key file {file} exceeds the 64 KiB limit"));
                }
                let bytes =
                    fs::read(file).map_err(|e| format!("cannot read key file {file}: {e}"))?;
                let key_bytes = parse_public_key_bytes(&bytes)?;
                let stem = Path::new(file)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let key_id = id.unwrap_or_else(|| {
                    if valid_name(&stem) {
                        stem
                    } else {
                        sha256(&key_bytes)[..16].to_string()
                    }
                });
                (key_id, key_bytes)
            };
            if !valid_name(&key_id) {
                return Err(format!("invalid key id: {key_id}"));
            }
            let mut keys = load_keyring();
            keys.retain(|k| k.id != key_id);
            keys.push(KeyEntry {
                id: key_id.clone(),
                public_key: b64_encode(&key_bytes),
                trust: trust.clone(),
            });
            keys.sort_by(|a, b| a.id.cmp(&b.id));
            save_keyring(&keys)?;
            println!(
                "Key '{key_id}' added to keyring (trust={trust})\nSHA256 {}",
                key_fingerprint(&key_bytes)
            );
            Ok(())
        }
        "remove" | "rm" => {
            let id = args.get(1).ok_or("usage: rdza key remove <ID>")?;
            let mut keys = load_keyring();
            let before = keys.len();
            keys.retain(|k| &k.id != id);
            let mut removed = keys.len() != before;
            if removed {
                save_keyring(&keys)?;
            }
            // Also drop a legacy config entry with the same id.
            if let Ok(mut config) = load_config() {
                if config
                    .block_mut("trusted_keys")
                    .and_then(|block| block.remove(id))
                    .is_some()
                {
                    save_config(&config)?;
                    removed = true;
                }
            }
            if !removed {
                return Err(format!("key not found: {id}"));
            }
            println!("Key '{id}' removed.");
            Ok(())
        }
        other => Err(format!(
            "unknown key action '{other}' (available: list, add <FILE.pub>, remove <ID>)"
        )),
    }
}

// --- audit --network / --licenses ---

pub fn audit_polish(args: &[String]) -> Option<Result<(), String>> {
    if args.iter().any(|a| a == "--network") {
        return Some(audit_network());
    }
    if args.iter().any(|a| a == "--licenses") {
        return Some(audit_licenses());
    }
    None
}

fn audit_network() -> Result<(), String> {
    let _ = sync_status(&[], &[]);
    let entries: Vec<StatusEntry> = load_status()
        .into_iter()
        .filter(|e| e.state == "installed")
        .collect();
    println!("RDZA network exposure audit (static, own system only; nothing is probed)");
    let mut findings = 0usize;
    for entry in &entries {
        let base = package_dir(&entry.name, &entry.version);
        let mut files = entry.files.clone();
        if files.is_empty() {
            crate::walk_files(&base, &base, &mut files);
        }
        for file in &files {
            let Some((kind, mut port)) = classify_exposure(file) else {
                continue;
            };
            // systemd socket/unit files may declare the listen port.
            if port == 0 && (file.ends_with(".socket") || file.ends_with(".service")) {
                if let Ok(text) = fs::read_to_string(base.join(file)) {
                    for line in text.lines() {
                        let line = line.trim();
                        if let Some(value) = line.strip_prefix("ListenStream=") {
                            port = value
                                .rsplit(':')
                                .next()
                                .and_then(|v| v.trim().parse().ok())
                                .unwrap_or(0);
                        }
                    }
                }
            }
            findings += 1;
            let port_text = if port == 0 {
                "port unknown".to_string()
            } else {
                format!("typical port {port}")
            };
            println!(
                "[exposure] {} {}: {kind} {file} ({port_text})",
                entry.name, entry.version
            );
        }
    }
    if findings == 0 {
        println!("No services, daemons or known server binaries in installed packages.");
    } else {
        println!("{findings} exposure finding(s). Recommendations:");
        println!("  - disable units you do not use (systemctl disable --now <unit> / remove the package)");
        println!("  - bind services to 127.0.0.1 unless they must be reachable from the LAN");
        println!("  - firewall the ports above; prefer key-only auth (e.g. sshd) and keep packages updated");
        println!(
            "  - this audit is static metadata only; verify what actually listens with: ss -tulpn"
        );
    }
    Ok(())
}

fn detect_license(entry: &StatusEntry) -> String {
    let base = package_dir(&entry.name, &entry.version);
    if let Ok(manifest) = read_manifest(&base) {
        if !manifest.package.license.is_empty() {
            return manifest.package.license;
        }
    }
    for candidate in ["LICENSE", "LICENSE.md", "LICENSE.txt", "COPYING", "NOTICE"] {
        if let Ok(text) = fs::read_to_string(base.join(candidate)) {
            let head: String = text
                .chars()
                .take(2048)
                .collect::<String>()
                .to_ascii_lowercase();
            let known = [
                ("mit license", "MIT"),
                ("apache license", "Apache-2.0"),
                ("gnu general public license", "GPL"),
                ("gnu lesser general public", "LGPL"),
                ("gnu affero", "AGPL"),
                ("mozilla public license", "MPL-2.0"),
                ("bsd 3-clause", "BSD-3-Clause"),
                ("bsd 2-clause", "BSD-2-Clause"),
                ("isc license", "ISC"),
                ("unlicense", "Unlicense"),
            ];
            for (needle, label) in known {
                if head.contains(needle) {
                    return label.to_string();
                }
            }
            return "declared in LICENSE (unrecognized)".into();
        }
    }
    "unknown".into()
}

fn audit_licenses() -> Result<(), String> {
    let _ = sync_status(&[], &[]);
    let entries: Vec<StatusEntry> = load_status()
        .into_iter()
        .filter(|e| e.state == "installed")
        .collect();
    if entries.is_empty() {
        println!("No packages installed.");
        return Ok(());
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in &entries {
        let license = detect_license(entry);
        *counts.entry(license.clone()).or_insert(0) += 1;
        println!("{} {}  {license}", entry.name, entry.version);
    }
    println!("License summary:");
    for (license, count) in counts {
        println!("  {license}: {count}");
    }
    Ok(())
}

// --- gc ---

pub fn gc_command(args: &[String]) -> Result<(), String> {
    let dry_run = args
        .iter()
        .any(|a| a == "--dry-run" || a == "-s" || a == "--simulate");
    let (yes, _) = yes_flag(args);
    let cache = cache_dir();
    if !cache.exists() {
        println!("Package cache is empty; nothing to collect.");
        return Ok(());
    }
    let _ = sync_status(&[], &[]);
    let mut keep: BTreeSet<String> = load_status()
        .iter()
        .filter(|e| e.state == "installed")
        .map(|e| format!("{}-{}.tar.gz", e.name, e.version))
        .collect();
    let index = cached_index().or_else(|| fetch_index().ok());
    match &index {
        Some(idx) => {
            for release in &idx.packages {
                keep.insert(format!("{}-{}.tar.gz", release.name, release.version));
            }
        }
        None => {
            if !dry_run {
                return Err(
                    "no cached or reachable index; refusing gc without index knowledge (use --dry-run to preview status-only selection)"
                        .into(),
                );
            }
            eprintln!(
                "rdza: warning: no index available; dry-run selection uses installed status only"
            );
        }
    }
    let mut files: Vec<CacheFile> = Vec::new();
    for entry in fs::read_dir(&cache).map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let bytes = fs::read(&path).unwrap_or_default();
        files.push(CacheFile {
            name,
            sha256: sha256(&bytes),
            size: bytes.len() as u64,
        });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    let (remove, duplicates) = gc_select(&files, &keep);
    for (hash, names) in &duplicates {
        println!(
            "duplicate content sha256 {}: {}",
            &hash[..16.min(hash.len())],
            names.join(", ")
        );
    }
    if remove.is_empty() {
        println!(
            "Cache is clean: {} archive(s), nothing to collect.",
            files.len()
        );
        return Ok(());
    }
    let reclaim: u64 = files
        .iter()
        .filter(|f| remove.contains(&f.name))
        .map(|f| f.size)
        .sum();
    for name in &remove {
        println!("  {} {name}", if dry_run { "would remove" } else { "-" });
    }
    println!(
        "{} archive(s), {} reclaimable{}",
        remove.len(),
        human_size(reclaim),
        if dry_run { " (dry run)" } else { "" }
    );
    if dry_run {
        return Ok(());
    }
    if !confirm_yes(yes, "Remove these cached archives?") {
        println!("Aborted.");
        return Ok(());
    }
    for name in &remove {
        fs::remove_file(cache.join(name)).map_err(|e| e.to_string())?;
    }
    println!("Removed {} cached archive(s).", remove.len());
    Ok(())
}

// --- apply ---

pub fn apply_command(args: &[String]) -> Result<(), String> {
    let (yes, rest) = yes_flag(args);
    let path = rest
        .first()
        .ok_or("usage: rdza apply <PROFILE.rdza> [-y]")?;
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let profile = parse_apply_profile(&text)?;
    let _ = sync_status(&[], &[]);
    let installed_list: Vec<(String, String)> = load_status()
        .iter()
        .filter(|e| e.state == "installed")
        .map(|e| (e.name.clone(), e.version.clone()))
        .collect();
    let held: BTreeSet<String> = load_status()
        .iter()
        .filter(|e| e.hold)
        .map(|e| e.name.clone())
        .collect();
    let diff = apply_diff(&profile, &installed_list, &held);
    if diff.install.is_empty() && diff.remove.is_empty() && diff.hold.is_empty() {
        println!("Profile already applied; nothing to do (idempotent).");
        return Ok(());
    }
    println!("Apply diff for {path}:");
    for spec in &diff.install {
        println!("  + install {spec}");
    }
    for name in &diff.remove {
        println!("  - remove {name}");
    }
    for name in &diff.hold {
        println!("  = hold {name}");
    }
    if !confirm_yes(yes, "Apply this profile?") {
        println!("Aborted.");
        return Ok(());
    }
    if !diff.remove.is_empty() {
        let mut remove_args = vec!["-y".to_string()];
        remove_args.extend(diff.remove.clone());
        crate::apt_remove(&remove_args, false)?;
    }
    if !diff.install.is_empty() {
        let mut install_args = vec!["-y".to_string()];
        install_args.extend(diff.install.clone());
        crate::apt_install(&install_args)?;
    }
    if !diff.hold.is_empty() {
        let _ = sync_status(&[], &[]);
        let mut entries = load_status();
        for entry in entries.iter_mut() {
            if diff.hold.contains(&entry.name) {
                entry.hold = true;
            }
        }
        save_status(&entries)?;
        for name in &diff.hold {
            println!("{name} held");
        }
    }
    println!("Profile applied.");
    Ok(())
}

// --- verify ---

pub fn verify_command(args: &[String]) -> Result<(), String> {
    if load_status().is_empty() {
        let _ = sync_status(&[], &[]);
    }
    let only = args.first().cloned();
    let entries: Vec<StatusEntry> = load_status()
        .into_iter()
        .filter(|e| e.state == "installed")
        .filter(|e| only.as_ref().map(|name| &e.name == name).unwrap_or(true))
        .collect();
    if entries.is_empty() {
        return Err(match only {
            Some(name) => format!("package not installed: {name}"),
            None => "no packages installed".into(),
        });
    }
    let mut problems: Vec<String> = Vec::new();
    for entry in &entries {
        let base = package_dir(&entry.name, &entry.version);
        if !base.exists() {
            problems.push(format!(
                "{} {}: package directory missing",
                entry.name, entry.version
            ));
            continue;
        }
        let mut missing = 0usize;
        for file in &entry.files {
            if !base.join(file).exists() {
                missing += 1;
                if missing <= 5 {
                    problems.push(format!(
                        "{} {}: missing file {file}",
                        entry.name, entry.version
                    ));
                }
            }
        }
        if missing > 5 {
            problems.push(format!(
                "{} {}: {} missing file(s) total",
                entry.name, entry.version, missing
            ));
        }
        // Checksum where recorded: status archive SHA-256 vs cache copy.
        if entry.sha256.len() == 64 {
            let cache_file = cache_dir().join(format!("{}-{}.tar.gz", entry.name, entry.version));
            if let Ok(bytes) = fs::read(&cache_file) {
                if sha256(&bytes) != entry.sha256.to_ascii_lowercase() {
                    problems.push(format!(
                        "{} {}: cached archive modified (SHA-256 mismatch)",
                        entry.name, entry.version
                    ));
                }
            }
        }
        // Untracked extra files are reported, not treated as corruption.
        let mut actual = Vec::new();
        crate::walk_files(&base, &base, &mut actual);
        let tracked: BTreeSet<&String> = entry.files.iter().collect();
        let extra: Vec<&String> = actual.iter().filter(|f| !tracked.contains(f)).collect();
        if !extra.is_empty() && !entry.files.is_empty() {
            println!(
                "[note] {} {}: {} untracked file(s), e.g. {}",
                entry.name,
                entry.version,
                extra.len(),
                extra[0]
            );
        }
        if missing == 0 {
            println!(
                "[ok] {} {} ({} tracked files)",
                entry.name,
                entry.version,
                entry.files.len()
            );
        }
    }
    if problems.is_empty() {
        println!("Verify: all tracked files present, recorded checksums match.");
        Ok(())
    } else {
        Err(format!(
            "verify found problems:\n  - {}",
            problems.join("\n  - ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, manual: bool, depends: &[&str]) -> PkgNode {
        PkgNode {
            name: name.into(),
            version: "1.0.0".into(),
            manual,
            depends: depends.iter().map(|d| d.to_string()).collect(),
            provides: Vec::new(),
        }
    }

    #[test]
    fn snapshot_metadata_roundtrips() {
        let meta = SnapshotMeta {
            name: "gen-1".into(),
            created: 1_700_000_000,
            packages: vec!["core@1.2.0".into(), "app@2.0.0".into()],
        };
        let parsed = parse_snapshot_meta(&snapshot_meta_text(&meta)).unwrap();
        assert_eq!(parsed, meta);
        let current: BTreeSet<String> = ["app@1.0.0".into(), "old@0.1.0".into()].into();
        let target: BTreeSet<String> = ["app@2.0.0".into(), "core@1.2.0".into()].into();
        let (install, remove, changes) = snapshot_diff(&current, &target);
        assert_eq!(install, vec!["core@1.2.0"]);
        assert_eq!(remove, vec!["old"]);
        assert_eq!(
            changes,
            vec![("app".to_string(), "1.0.0".to_string(), "2.0.0".to_string())]
        );
    }

    #[test]
    fn why_chain_finds_manual_root_and_orphans() {
        let nodes = vec![
            node("app", true, &["lib"]),
            node("lib", false, &["core"]),
            node("core", false, &[]),
            node("orphan", false, &[]),
        ];
        assert_eq!(
            why_chain(&nodes, "core").unwrap(),
            vec!["app", "lib", "core"]
        );
        assert_eq!(why_chain(&nodes, "app").unwrap(), vec!["app"]);
        assert!(why_chain(&nodes, "orphan").is_none());
        assert!(why_chain(&nodes, "missing").is_none());
        assert_eq!(required_by(&nodes, "lib"), vec!["app"]);
    }

    #[test]
    fn bundle_manifest_roundtrips_and_checksum_verifies() {
        let entries = vec![BundleEntry {
            name: "core".into(),
            version: "1.2.0".into(),
            file: "core-1.2.0.tar.gz".into(),
            sha256: "a".repeat(64),
            manual: false,
        }];
        let parsed = parse_bundle_manifest(&bundle_manifest_text(&entries, 42)).unwrap();
        assert_eq!(parsed, entries);
        let good: BTreeMap<String, String> = [("core-1.2.0.tar.gz".into(), "a".repeat(64))].into();
        assert!(verify_bundle_entries(&entries, &good).is_empty());
        let bad: BTreeMap<String, String> = [("core-1.2.0.tar.gz".into(), "b".repeat(64))].into();
        assert_eq!(verify_bundle_entries(&entries, &bad).len(), 1);
        assert_eq!(verify_bundle_entries(&entries, &BTreeMap::new()).len(), 1);
    }

    #[test]
    fn bundle_manifest_rejects_path_traversal() {
        let evil = "bundle {\n    created = \"1\"\n}\npackage {\n    name = \"core\"\n    version = \"1.0.0\"\n    file = \"../../config.rdza\"\n    sha256 = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n    manual = true\n}\n";
        assert!(parse_bundle_manifest(evil).is_err());
        let evil_name = evil
            .replace("../../config.rdza", "core-1.0.0.tar.gz")
            .replace("name = \"core\"", "name = \"../core\"");
        assert!(parse_bundle_manifest(&evil_name).is_err());
    }

    #[test]
    fn keyring_roundtrips_and_fingerprint_is_grouped_sha256() {
        let key = [7u8; 32];
        let fingerprint = key_fingerprint(&key);
        assert_eq!(fingerprint.replace(' ', ""), sha256(&key));
        assert_eq!(fingerprint.split(' ').count(), 16);
        let keys = vec![KeyEntry {
            id: "main".into(),
            public_key: b64_encode(&key),
            trust: "full".into(),
        }];
        assert_eq!(parse_keyring(&keyring_text(&keys)).unwrap(), keys);
        assert_eq!(b64_decode(&b64_encode(&key)).unwrap(), key.to_vec());
        // base64, hex and OpenSSH forms of the same key parse equally.
        assert_eq!(
            parse_public_key_bytes(b64_encode(&key).as_bytes()).unwrap(),
            key.to_vec()
        );
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            parse_public_key_bytes(hex.as_bytes()).unwrap(),
            key.to_vec()
        );
        let mut blob = Vec::new();
        blob.extend_from_slice(&11u32.to_be_bytes());
        blob.extend_from_slice(b"ssh-ed25519");
        blob.extend_from_slice(&32u32.to_be_bytes());
        blob.extend_from_slice(&key);
        let line = format!("ssh-ed25519 {} comment", b64_encode(&blob));
        assert_eq!(
            parse_public_key_bytes(line.as_bytes()).unwrap(),
            key.to_vec()
        );
    }

    #[test]
    fn gc_selects_stale_and_duplicate_archives() {
        let file = |name: &str, hash: &str| CacheFile {
            name: name.into(),
            sha256: hash.into(),
            size: 10,
        };
        let files = vec![
            file("core-1.0.0.tar.gz", "aa"),
            file("core-copy.tar.gz", "aa"),
            file("stale-0.1.0.tar.gz", "bb"),
            file("app-2.0.0.tar.gz", "cc"),
        ];
        let keep: BTreeSet<String> = [
            "core-1.0.0.tar.gz".into(),
            "core-copy.tar.gz".into(),
            "app-2.0.0.tar.gz".into(),
        ]
        .into();
        let (remove, duplicates) = gc_select(&files, &keep);
        assert_eq!(remove, vec!["core-copy.tar.gz", "stale-0.1.0.tar.gz"]);
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0].1.len(), 2);
    }

    #[test]
    fn apply_diff_is_idempotent() {
        let profile = parse_apply_profile(
            "packages {\n    install = [\"app\", \"core@=1.2.0\"]\n    remove = [\"old\"]\n    hold = [\"app\", \"core\"]\n}\n",
        )
        .unwrap();
        let installed = vec![
            ("app".to_string(), "1.0.0".to_string()),
            ("old".to_string(), "0.1.0".to_string()),
        ];
        let held: BTreeSet<String> = ["app".into()].into();
        let diff = apply_diff(&profile, &installed, &held);
        assert_eq!(diff.install, vec!["core@=1.2.0"]);
        assert_eq!(diff.remove, vec!["old"]);
        assert!(diff.hold.is_empty());
        // After applying, the same profile produces an empty diff.
        let after = vec![
            ("app".to_string(), "1.0.0".to_string()),
            ("core".to_string(), "1.2.0".to_string()),
        ];
        let held_after: BTreeSet<String> = ["app".into(), "core".into()].into();
        assert_eq!(
            apply_diff(&profile, &after, &held_after),
            ApplyDiff::default()
        );
    }

    #[test]
    fn graph_dot_contains_nodes_and_edges() {
        let nodes = vec![node("app", true, &["lib"]), node("lib", false, &[])];
        let dot = graph_dot(&nodes, Some("app"));
        assert!(dot.starts_with("digraph rdza {"));
        assert!(dot.contains("\"app\" -> \"lib\";"));
        assert!(dot.contains("shape=box"));
        assert!(dot.contains("shape=ellipse"));
    }

    #[test]
    fn audit_detail_redacts_secrets_and_urls() {
        let args: Vec<String> = vec![
            "add".into(),
            "main".into(),
            "A".repeat(44),
            "https://user:token@example.test/index.json".into(),
            "/home/user/bundle.tar.gz".into(),
            "-y".into(),
        ];
        let detail = audit_detail("key", &args);
        assert!(!detail.contains("token"));
        assert!(!detail.contains(&"A".repeat(44)));
        assert!(detail.contains("<redacted>"));
        assert!(detail.contains("bundle.tar.gz"));
        assert!(is_mutating("snapshot"));
        assert!(!is_mutating("why"));
    }

    #[test]
    fn exposure_classification() {
        assert_eq!(
            classify_exposure("usr/lib/systemd/system/sshd.service"),
            Some(("systemd-unit", 0))
        );
        assert_eq!(
            classify_exposure("etc/systemd/system/app.socket"),
            Some(("systemd-socket", 0))
        );
        assert_eq!(
            classify_exposure("etc/init.d/nginx"),
            Some(("init-script", 0))
        );
        assert_eq!(
            classify_exposure("usr/sbin/sshd"),
            Some(("server-binary", 22))
        );
        assert_eq!(classify_exposure("usr/bin/hello"), None);
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KiB");
    }
}
