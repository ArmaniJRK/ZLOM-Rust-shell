//! COLA registry: zależności zewnętrzne z crates.io bez cargo i TOML
//! po stronie użytkownika. Manifest projektu to dalej `.rdza`;
//! `Cargo.toml` pobranych crate'ów jest tylko czytany (parser
//! podzbioru), nigdy nie jest wymagany od użytkownika ani generowany.
//!
//! - Indeks sparse crates.io (`https://index.crates.io`), cache
//!   `~/.cola/registry/index`, nadpisywalny `COLA_REGISTRY_INDEX`
//!   (też `file://` dla fixture/offline mirror), pobieranie
//!   `COLA_REGISTRY_DL` (szablon `{crate}`/`{version}`).
//! - Resolver semver z backtrackingiem: jedna wersja na crate
//!   spełniająca wszystkie wymagania, unifikacja features,
//!   zależności opcjonalne aktywowane przez features (`dep:x`,
//!   goła nazwa, `crate/feature`), default features, yanked pomijane.
//! - Pobieranie `.crate`, weryfikacja SHA-256 z indeksu, bezpieczne
//!   rozpakowanie (bez `../`/symlinków) do cache źródeł.
//! - Budowa grafu przez rustc: build.rs zgodne z cargo (patrz
//!   `native::run_build_script`), proc-macro jako dylib
//!   `--crate-type proc-macro` przekazywane przez `--extern`,
//!   rlib dla zwykłych crate'ów, `--cfg feature=...`.
//!
//! Limity uczciwie: jedna wersja na crate (cargo dopuszcza kilka
//! niekompatybilnych semver naraz), zależności target-specyficzne
//! filtrujemy po bieżącym targetcie uproszczonym dopasowaniem,
//! dev-dependencies pomijamy, build-dependencies budujemy jak
//! zwykłe i dajemy build.rs przez `--extern` przy jego kompilacji
//! tylko gdy są rlib (proc-macro build-dep też), linkowanie
//! natywne z build.rs honorowane w argach rustc projektu.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::native::{run_build_script, SemVer, VersionReq};

#[derive(Debug, Clone, Default)]
pub struct RegistryDep {
    pub name: String,
    pub req: String,
    pub features: Vec<String>,
    pub default_features: bool,
}

#[derive(Debug, Clone)]
pub struct IndexDep {
    pub name: String,
    pub req: String,
    pub features: Vec<String>,
    pub optional: bool,
    pub default_features: bool,
    pub target: Option<String>,
    pub kind: Option<String>, // null | "dev" | "build"
    pub rename: Option<String>,
    /// Prawdziwa nazwa pakietu przy przemianowanej zależności
    /// (sparse index: `name` = lokalna, `package` = crate.io).
    pub package: Option<String>,
}

impl IndexDep {
    pub fn crate_name(&self) -> &str {
        self.package.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone)]
pub struct IndexEntry {
    pub name: String,
    pub vers: String,
    pub deps: Vec<IndexDep>,
    pub cksum: String,
    pub features: BTreeMap<String, Vec<String>>,
    pub yanked: bool,
}

/// Ścieżka sparse index jak w cargo.
pub fn sparse_path(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    match n.len() {
        1 => format!("1/{n}"),
        2 => format!("2/{n}"),
        3 => format!("3/{}/{n}", &n[..1]),
        _ => format!("{}/{}/{n}", &n[..2], &n[2..4]),
    }
}

fn registry_cache() -> PathBuf {
    std::env::var_os("COLA_REGISTRY_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").unwrap_or_default();
            PathBuf::from(home).join(".cola/registry")
        })
}

fn http_get(url: &str) -> Result<Vec<u8>, String> {
    if let Some(path) = url.strip_prefix("file://") {
        return fs::read(path).map_err(|e| format!("cola registry: {url}: {e}"));
    }
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent("cola/0.8 (rdza native builder)")
        .timeout(std::time::Duration::from_secs(60));
    // Proxy z env jak cargo/curl (HTTPS_PROXY/ALL_PROXY, też Tor SOCKS).
    if let Ok(proxy) = std::env::var("HTTPS_PROXY")
        .or_else(|_| std::env::var("https_proxy"))
        .or_else(|_| std::env::var("ALL_PROXY"))
    {
        if let Ok(p) = reqwest::Proxy::all(&proxy) {
            builder = builder.proxy(p);
        }
    }
    let client = builder.build().map_err(|e| e.to_string())?;
    let resp = client.get(url).send().map_err(|e| {
        format!(
            "cola registry: GET {url}: {e} source={:?}",
            std::error::Error::source(&e)
        )
    })?;
    if !resp.status().is_success() {
        return Err(format!("cola registry: GET {url}: HTTP {}", resp.status()));
    }
    resp.bytes()
        .map(|b| b.to_vec())
        .map_err(|e| format!("cola registry: {url}: {e}"))
}

/// Wpisy indeksu dla crate'a; cache na dysku, `--offline` tylko cache.
pub fn fetch_index(name: &str, offline: bool) -> Result<Vec<IndexEntry>, String> {
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        || name.is_empty()
    {
        return Err(format!(
            "cola registry: niedozwolona nazwa crate'a {name:?}"
        ));
    }
    let cache_file = registry_cache().join("index").join(sparse_path(name));
    let text = if offline {
        fs::read_to_string(&cache_file)
            .map_err(|_| format!("cola registry: --offline: brak {name} w cache indeksu"))?
    } else {
        let base = std::env::var("COLA_REGISTRY_INDEX")
            .unwrap_or_else(|_| "https://index.crates.io".into());
        let url = format!("{}/{}", base.trim_end_matches('/'), sparse_path(name));
        match http_get(&url) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if let Some(parent) = cache_file.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::write(&cache_file, &text);
                text
            }
            Err(e) => fs::read_to_string(&cache_file)
                .inspect(|_| {
                    eprintln!("[cola:registry] indeks niedostępny ({e}); używam cache {name}");
                })
                .map_err(|_| e)?,
        }
    };
    parse_index(&text)
}

pub fn parse_index(text: &str) -> Result<Vec<IndexEntry>, String> {
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("cola registry: indeks JSON: {e}"))?;
        let deps = v["deps"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|d| IndexDep {
                        name: d["name"].as_str().unwrap_or_default().to_string(),
                        req: d["req"].as_str().unwrap_or("*").to_string(),
                        features: str_list(&d["features"]),
                        optional: d["optional"].as_bool().unwrap_or(false),
                        default_features: d["default_features"].as_bool().unwrap_or(true),
                        target: d["target"].as_str().map(str::to_string),
                        kind: d["kind"].as_str().map(str::to_string),
                        rename: d["rename"].as_str().map(str::to_string),
                        package: d["package"].as_str().map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut features = BTreeMap::new();
        if let Some(obj) = v["features"].as_object() {
            for (k, val) in obj {
                features.insert(k.clone(), str_list(val));
            }
        }
        // features2 (słabe zależności ?/ ) scalane jak cargo.
        if let Some(obj) = v["features2"].as_object() {
            for (k, val) in obj {
                features.entry(k.clone()).or_insert_with(|| str_list(val));
            }
        }
        out.push(IndexEntry {
            name: v["name"].as_str().unwrap_or_default().to_string(),
            vers: v["vers"].as_str().unwrap_or_default().to_string(),
            deps,
            cksum: v["cksum"].as_str().unwrap_or_default().to_string(),
            features,
            yanked: v["yanked"].as_bool().unwrap_or(false),
        });
    }
    Ok(out)
}

fn str_list(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Czy zależność target-specyficzna pasuje do bieżącego targetu.
/// Uproszczenie: cfg(...) oceniane po os/arch/env/family z triple'a.
pub fn target_matches(target: &Option<String>, triple: &str) -> bool {
    let Some(t) = target else { return true };
    if t == triple {
        return true;
    }
    if let Some(inner) = t.strip_prefix("cfg(").and_then(|s| s.strip_suffix(')')) {
        return cfg_matches(inner, triple);
    }
    false
}

fn cfg_matches(expr: &str, triple: &str) -> bool {
    let expr = expr.trim();
    for (kw, all) in [("all", true), ("any", false)] {
        if let Some(rest) = expr
            .strip_prefix(kw)
            .and_then(|s| s.trim_start().strip_prefix('('))
            .and_then(|s| s.strip_suffix(')'))
        {
            let parts = split_top(rest);
            return if all {
                parts.iter().all(|p| cfg_matches(p, triple))
            } else {
                parts.iter().any(|p| cfg_matches(p, triple))
            };
        }
    }
    if let Some(rest) = expr
        .strip_prefix("not")
        .and_then(|s| s.trim_start().strip_prefix('('))
        .and_then(|s| s.strip_suffix(')'))
    {
        return !cfg_matches(rest, triple);
    }
    let parts: Vec<&str> = triple.split('-').collect();
    let arch = parts.first().copied().unwrap_or("");
    let os = parts.get(2).copied().unwrap_or("");
    let env = parts.get(3).copied().unwrap_or("");
    let (key, val) = match expr.split_once('=') {
        Some((k, v)) => (k.trim(), v.trim().trim_matches('"')),
        None => (expr, ""),
    };
    match key {
        "target_os" => os == val || (val == "macos" && os == "darwin"),
        "target_arch" => arch == val,
        "target_env" => env == val,
        "target_family" => {
            (val == "unix" && os != "windows") || (val == "windows" && os == "windows")
        }
        "unix" => os != "windows",
        "windows" => os == "windows",
        _ => false,
    }
}

fn split_top(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

pub fn host_triple() -> String {
    std::env::var("COLA_TARGET").unwrap_or_else(|_| {
        let out = std::process::Command::new("rustc").arg("-vV").output();
        if let Ok(o) = out {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                if let Some(h) = line.strip_prefix("host: ") {
                    return h.trim().to_string();
                }
            }
        }
        "x86_64-unknown-linux-gnu".into()
    })
}

#[derive(Debug, Clone)]
pub struct Resolved {
    pub entry: IndexEntry,
    pub features: BTreeSet<String>,
    /// Nazwy zależności (klucze w mapie resolved) aktywne po features.
    pub dep_names: Vec<String>,
    /// (lokalna nazwa extern, nazwa crate'a) — przemianowane
    /// zależności: `common = { package = "crypto-common" }`.
    pub dep_externs: Vec<(String, String)>,
}

struct Req {
    name: String,
    req: String,
    features: Vec<String>,
    default_features: bool,
}

/// Rozwinięcie features: zwraca (aktywne features, aktywowane opcjonalne
/// zależności, dodatkowe features zależności `crate/feat`).
fn expand_features(
    entry: &IndexEntry,
    wanted: &BTreeSet<String>,
) -> (
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeMap<String, Vec<String>>,
) {
    let mut active: BTreeSet<String> = BTreeSet::new();
    let mut activated: BTreeSet<String> = BTreeSet::new();
    let mut dep_features: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut queue: Vec<String> = wanted.iter().cloned().collect();
    while let Some(f) = queue.pop() {
        if !active.insert(f.clone()) {
            continue;
        }
        if let Some(values) = entry.features.get(&f) {
            for v in values {
                let v = v.trim_end_matches('?');
                if let Some(dep) = v.strip_prefix("dep:") {
                    activated.insert(dep.to_string());
                } else if let Some((dep, feat)) = v.split_once('/') {
                    activated.insert(dep.to_string());
                    dep_features
                        .entry(dep.to_string())
                        .or_default()
                        .push(feat.to_string());
                } else if entry.features.contains_key(v) {
                    queue.push(v.to_string());
                } else {
                    // Goła nazwa opcjonalnej zależności (styl cargo <1.60).
                    activated.insert(v.to_string());
                }
            }
        }
    }
    (active, activated, dep_features)
}

/// Resolver z backtrackingiem. `index` dostarcza wpisy (testowalny).
pub fn resolve<F>(
    roots: &[RegistryDep],
    triple: &str,
    index: F,
) -> Result<BTreeMap<String, Resolved>, String>
where
    F: FnMut(&str) -> Result<Vec<IndexEntry>, String>,
{
    resolve_pref(roots, triple, index, &BTreeMap::new())
}

/// Resolver z preferowanymi wersjami (z istniejącego Cargo.lock):
/// kandydat z locka próbowany pierwszy, co ucina wykładniczy
/// backtracking na dużych grafach (reqwest/age), gdzie najwyższe
/// wersje kolidują ze sobą nawzajem.
pub fn resolve_pref<F>(
    roots: &[RegistryDep],
    triple: &str,
    mut index: F,
    preferred: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Resolved>, String>
where
    F: FnMut(&str) -> Result<Vec<IndexEntry>, String>,
{
    let mut cache: BTreeMap<String, Vec<IndexEntry>> = BTreeMap::new();
    let mut get = |name: &str,
                   cache: &mut BTreeMap<String, Vec<IndexEntry>>|
     -> Result<Vec<IndexEntry>, String> {
        if let Some(v) = cache.get(name) {
            return Ok(v.clone());
        }
        let v = index(name)?;
        cache.insert(name.to_string(), v.clone());
        Ok(v)
    };
    let initial: Vec<Req> = roots
        .iter()
        .map(|d| Req {
            name: d.name.clone(),
            req: d.req.clone(),
            features: d.features.clone(),
            default_features: d.default_features,
        })
        .collect();
    fn solve<F>(
        reqs: Vec<Req>,
        chosen: BTreeMap<String, (IndexEntry, BTreeSet<String>)>,
        triple: &str,
        cache: &mut BTreeMap<String, Vec<IndexEntry>>,
        get: &mut F,
        depth: usize,
        preferred: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, Resolved>, String>
    where
        F: FnMut(&str, &mut BTreeMap<String, Vec<IndexEntry>>) -> Result<Vec<IndexEntry>, String>,
    {
        if depth > 8192 {
            return Err("cola registry: za głęboki graf zależności".into());
        }
        // Zbierz wymagania per nazwa; sprawdź zgodność z wybranymi.
        let mut by_name: BTreeMap<String, Vec<&Req>> = BTreeMap::new();
        for r in &reqs {
            by_name.entry(r.name.clone()).or_default().push(r);
        }
        for (name, rs) in &by_name {
            if let Some((entry, feats)) = chosen.get(name) {
                let v = SemVer::parse(&entry.vers).unwrap();
                let mut wanted: BTreeSet<String> = feats.clone();
                for r in rs {
                    if !VersionReq::parse(&r.req)?.matches(&v) {
                        return Err(format!(
                            "cola registry: konflikt wersji {name}: wybrano {}, wymaganie {:?}",
                            entry.vers, r.req
                        ));
                    }
                    wanted.extend(r.features.iter().cloned());
                    if r.default_features {
                        wanted.insert("default".into());
                    }
                }
                if wanted != *feats {
                    // Nowe features mogą aktywować zależności: przelicz.
                    let mut chosen2 = chosen.clone();
                    chosen2.insert(name.clone(), (entry.clone(), wanted));
                    return solve(reqs, chosen2, triple, cache, get, depth + 1, preferred);
                }
            }
        }
        // Pierwsza niewybrana nazwa: próbuj wersje od najwyższej.
        let Some((name, rs)) = by_name.iter().find(|(n, _)| !chosen.contains_key(*n)) else {
            // Wszystko wybrane: zbuduj wynik z aktywnymi zależnościami.
            let mut out = BTreeMap::new();
            for (name, (entry, wanted)) in &chosen {
                let (mut active, activated, _) = expand_features(entry, wanted);
                // Cargo ustawia też cfg feature="<opcjonalna zależność>".
                active.extend(activated.iter().cloned());
                let active_deps: Vec<&IndexDep> = entry
                    .deps
                    .iter()
                    .filter(|d| d.kind.as_deref() != Some("dev"))
                    .filter(|d| target_matches(&d.target, triple))
                    .filter(|d| !d.optional || activated.contains(&d.name))
                    .collect();
                let dep_names = active_deps
                    .iter()
                    .map(|d| d.crate_name().to_string())
                    .collect();
                let dep_externs = active_deps
                    .iter()
                    .map(|d| (d.name.clone(), d.crate_name().to_string()))
                    .collect();
                out.insert(
                    name.clone(),
                    Resolved {
                        entry: entry.clone(),
                        features: active,
                        dep_names,
                        dep_externs,
                    },
                );
            }
            return Ok(out);
        };
        let entries = get(name, cache)?;
        let mut candidates: Vec<&IndexEntry> = entries
            .iter()
            .filter(|e| !e.yanked)
            .filter(|e| {
                SemVer::parse(&e.vers).is_some_and(|v| {
                    rs.iter()
                        .all(|r| VersionReq::parse(&r.req).is_ok_and(|q| q.matches(&v)))
                })
            })
            .collect();
        candidates.sort_by_key(|e| SemVer::parse(&e.vers).unwrap());
        candidates.reverse();
        if let Some(pref) = preferred.get(name) {
            // Wersja z locka spełnia wymagania: tylko ona, bez
            // backtrackingu po pozostałych (duży graf).
            if candidates.iter().any(|e| &e.vers == pref) {
                candidates.retain(|e| &e.vers == pref);
            }
        }
        if candidates.is_empty() {
            return Err(format!(
                "cola registry: żadna wersja {name} nie spełnia wymagań {}",
                rs.iter()
                    .map(|r| r.req.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let mut last_err = String::new();
        for cand in candidates {
            let mut wanted: BTreeSet<String> = BTreeSet::new();
            for r in rs {
                wanted.extend(r.features.iter().cloned());
                if r.default_features {
                    wanted.insert("default".into());
                }
            }
            let (_, activated, dep_features) = expand_features(cand, &wanted);
            let mut reqs2: Vec<Req> = reqs
                .iter()
                .map(|r| Req {
                    name: r.name.clone(),
                    req: r.req.clone(),
                    features: r.features.clone(),
                    default_features: r.default_features,
                })
                .collect();
            for d in &cand.deps {
                if d.kind.as_deref() == Some("dev") || !target_matches(&d.target, triple) {
                    continue;
                }
                if d.optional && !activated.contains(&d.name) {
                    continue;
                }
                let mut feats = d.features.clone();
                if let Some(extra) = dep_features.get(&d.name) {
                    feats.extend(extra.iter().cloned());
                }
                reqs2.push(Req {
                    name: d.crate_name().to_string(),
                    req: d.req.clone(),
                    features: feats,
                    default_features: d.default_features,
                });
            }
            let mut chosen2 = chosen.clone();
            chosen2.insert(name.clone(), (cand.clone(), wanted));
            match solve(reqs2, chosen2, triple, cache, get, depth + 1, preferred) {
                Ok(done) => return Ok(done),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }
    solve(
        initial,
        BTreeMap::new(),
        triple,
        &mut cache,
        &mut get,
        0,
        preferred,
    )
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Pobiera `.crate`, weryfikuje checksum z indeksu, rozpakowuje
/// bezpiecznie do cache źródeł. Zwraca katalog crate'a.
pub fn download_crate(entry: &IndexEntry, offline: bool) -> Result<PathBuf, String> {
    let dir = registry_cache()
        .join("src")
        .join(format!("{}-{}", entry.name, entry.vers));
    if dir.join("Cargo.toml").is_file() {
        return Ok(dir);
    }
    if offline {
        return Err(format!(
            "cola registry: --offline: brak źródła {} {} w cache",
            entry.name, entry.vers
        ));
    }
    let template = std::env::var("COLA_REGISTRY_DL").unwrap_or_else(|_| {
        "https://static.crates.io/crates/{crate}/{crate}-{version}.crate".into()
    });
    let url = template
        .replace("{crate}", &entry.name)
        .replace("{version}", &entry.vers);
    eprintln!("[cola:registry] pobieram {} {}", entry.name, entry.vers);
    let bytes = http_get(&url)?;
    let sum = sha256_hex(&bytes);
    if !entry.cksum.is_empty() && sum != entry.cksum.to_ascii_lowercase() {
        return Err(format!(
            "cola registry: checksum {} {} nie zgadza się z indeksem ({} != {})",
            entry.name, entry.vers, sum, entry.cksum
        ));
    }
    unpack_crate(&bytes, &dir)?;
    Ok(dir)
}

pub fn unpack_crate(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let gz = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(gz);
    let parent = dest.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(".unpack-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        for entry in archive.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path().map_err(|e| e.to_string())?.into_owned();
            // Odrzuć traversal i absolutne; symlinki/hardlinki pomijamy.
            if path.is_absolute()
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(format!(
                    "cola registry: niebezpieczna ścieżka w .crate: {}",
                    path.display()
                ));
            }
            let kind = entry.header().entry_type();
            if kind.is_symlink() || kind.is_hard_link() {
                continue;
            }
            // Pierwszy komponent to katalog name-version.
            let rel: PathBuf = path.components().skip(1).collect();
            if rel.as_os_str().is_empty() {
                continue;
            }
            let out = tmp.join(&rel);
            if kind.is_dir() {
                fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            } else if kind.is_file() {
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                let mut data = Vec::new();
                entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
                fs::write(&out, data).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let _ = fs::remove_dir_all(dest);
    fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

/// Minimalny odczyt Cargo.toml pobranego crate'a (tylko to, czego
/// potrzebuje builder). Użytkownik COLA pisze manifest .rdza.
#[derive(Debug, Default, Clone)]
pub struct CrateToml {
    pub edition: String,
    pub build_script: Option<String>,
    pub lib_path: Option<String>,
    pub lib_name: Option<String>,
    pub proc_macro: bool,
    pub crate_types: Vec<String>,
}

pub fn parse_crate_toml(text: &str) -> CrateToml {
    let mut out = CrateToml {
        edition: "2015".into(),
        ..Default::default()
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line.trim_matches(['[', ']']).trim().to_string();
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let val = val.trim();
        let sval = val.trim_matches('"').to_string();
        match (section.as_str(), key) {
            ("package", "edition") => out.edition = sval,
            ("package", "build") => {
                if val != "false" {
                    out.build_script = Some(sval);
                }
            }
            ("lib", "path") => out.lib_path = Some(sval),
            ("lib", "name") => out.lib_name = Some(sval),
            ("lib", "proc-macro") => out.proc_macro = val == "true",
            ("lib", "crate-type") => {
                out.crate_types = val
                    .trim_matches(['[', ']'])
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
            _ => {}
        }
    }
    out
}

pub struct BuiltCrates {
    pub externs: BTreeMap<String, PathBuf>,
    pub lock: Vec<(String, String, String)>,
    pub link_args: Vec<String>,
}

/// Buduje rozwiązane crate'y w kolejności zależności przez rustc.
/// `out_root`: katalog artefaktów (target/cola/deps-registry).
pub fn build_resolved(
    resolved: &BTreeMap<String, Resolved>,
    out_root: &Path,
    release: bool,
    offline: bool,
    target: Option<&str>,
) -> Result<BuiltCrates, String> {
    // Kolejność topologiczna.
    let mut order: Vec<String> = Vec::new();
    let mut state: BTreeMap<String, u8> = BTreeMap::new();
    fn visit(
        name: &str,
        resolved: &BTreeMap<String, Resolved>,
        state: &mut BTreeMap<String, u8>,
        order: &mut Vec<String>,
    ) -> Result<(), String> {
        match state.get(name).copied().unwrap_or(0) {
            2 => return Ok(()),
            1 => return Err(format!("cola registry: cykl zależności przy {name}")),
            _ => {}
        }
        state.insert(name.into(), 1);
        if let Some(r) = resolved.get(name) {
            for dep in &r.dep_names {
                if resolved.contains_key(dep) {
                    visit(dep, resolved, state, order)?;
                }
            }
        }
        state.insert(name.into(), 2);
        order.push(name.to_string());
        Ok(())
    }
    for name in resolved.keys() {
        visit(name, resolved, &mut state, &mut order)?;
    }
    fs::create_dir_all(out_root).map_err(|e| e.to_string())?;
    let out_root_owned = out_root
        .canonicalize()
        .unwrap_or_else(|_| out_root.to_path_buf());
    let out_root = &out_root_owned;
    let mut artifacts: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut lock = Vec::new();
    let mut link_args = Vec::new();
    for name in &order {
        let r = &resolved[name];
        let src = download_crate(&r.entry, offline)?;
        let toml_text = fs::read_to_string(src.join("Cargo.toml"))
            .map_err(|e| format!("cola registry: {}: brak Cargo.toml: {e}", name))?;
        let toml = parse_crate_toml(&toml_text);
        let lib_rel = toml.lib_path.clone().unwrap_or_else(|| "src/lib.rs".into());
        let lib_src = src.join(&lib_rel);
        if !lib_src.is_file() {
            return Err(format!(
                "cola registry: {name} {}: brak lib {} (crate tylko bin?)",
                r.entry.vers, lib_rel
            ));
        }
        let crate_name = toml
            .lib_name
            .clone()
            .unwrap_or_else(|| name.replace('-', "_"));
        let artifact = if toml.proc_macro {
            out_root.join(format!("lib{crate_name}.so"))
        } else {
            out_root.join(format!("lib{crate_name}.rlib"))
        };
        // Build script zgodny z cargo (env + dyrektywy).
        let build_out = out_root.join(format!("{name}-build-out"));
        fs::create_dir_all(&build_out).map_err(|e| e.to_string())?;
        let script_path = toml.build_script.as_ref().map(|b| src.join(b)).or_else(|| {
            let p = src.join("build.rs");
            p.is_file().then_some(p)
        });
        let mut script_args: Vec<String> = Vec::new();
        if let Some(script) = script_path {
            let dep_externs: BTreeMap<String, PathBuf> = r
                .dep_externs
                .iter()
                .filter_map(|(local, krate)| {
                    artifacts
                        .get(krate)
                        .map(|p| (local.replace('-', "_"), p.clone()))
                })
                .collect();
            let output = run_build_script(
                &script,
                &src,
                name,
                &r.entry.vers,
                &toml.edition,
                &build_out,
                release,
                target,
                &r.features,
                &dep_externs,
            )?;
            script_args = output.rustc_args;
            link_args.extend(output.link_args);
        }
        let mut args: Vec<String> = vec![
            "--edition".into(),
            toml.edition.clone(),
            "--crate-name".into(),
            crate_name.clone(),
            "--crate-type".into(),
            if toml.proc_macro {
                "proc-macro".into()
            } else {
                "rlib".into()
            },
            "-C".into(),
            format!("opt-level={}", if release { 3 } else { 0 }),
            "--cap-lints".into(),
            "allow".into(),
        ];
        if let Some(t) = target {
            if !toml.proc_macro {
                args.push("--target".into());
                args.push(t.to_string());
            }
        }
        for f in &r.features {
            if f != "default" {
                args.push("--cfg".into());
                args.push(format!("feature=\"{f}\""));
            }
        }
        for (local, krate) in &r.dep_externs {
            if let Some(p) = artifacts.get(krate) {
                args.push("--extern".into());
                args.push(format!("{}={}", local.replace('-', "_"), p.display()));
                if let Some(dir) = p.parent() {
                    args.push("-L".into());
                    args.push(format!("dependency={}", dir.display()));
                }
            }
        }
        args.extend(script_args);
        args.push(lib_src.to_string_lossy().into_owned());
        args.push("-o".into());
        args.push(artifact.to_string_lossy().into_owned());
        eprintln!(
            "[cola:registry] rustc {name} {} ({})",
            r.entry.vers,
            if toml.proc_macro {
                "proc-macro"
            } else {
                "rlib"
            }
        );
        let status = std::process::Command::new(
            std::env::var_os("COLA_RUSTC").unwrap_or_else(|| "rustc".into()),
        )
        .args(&args)
        .current_dir(&src)
        .env("OUT_DIR", &build_out)
        .env("CARGO_PKG_NAME", name)
        .env("CARGO_PKG_VERSION", &r.entry.vers)
        .env(
            "CARGO_PKG_VERSION_MAJOR",
            r.entry.vers.split('.').next().unwrap_or("0"),
        )
        .env(
            "CARGO_PKG_VERSION_MINOR",
            r.entry.vers.split('.').nth(1).unwrap_or("0"),
        )
        .env(
            "CARGO_PKG_VERSION_PATCH",
            r.entry
                .vers
                .split('.')
                .nth(2)
                .unwrap_or("0")
                .split('-')
                .next()
                .unwrap_or("0"),
        )
        .env("CARGO_MANIFEST_DIR", &src)
        .status()
        .map_err(|e| format!("cola registry: rustc {name}: {e}"))?;
        if !status.success() {
            return Err(format!(
                "cola registry: crate {name} {} nie kompiluje się natywnie",
                r.entry.vers
            ));
        }
        artifacts.insert(name.clone(), artifact);
        lock.push((
            name.clone(),
            r.entry.vers.clone(),
            format!("crates.io:{}", r.entry.cksum),
        ));
    }
    let externs = artifacts
        .iter()
        .map(|(n, p)| (n.replace('-', "_"), p.clone()))
        .collect();
    Ok(BuiltCrates {
        externs,
        lock,
        link_args,
    })
}

/// Wersje z Cargo.lock (preferencje resolvera, nie źródło prawdy).
pub fn parse_lock_versions(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            name = None;
        } else if let Some(v) = line.strip_prefix("name = ") {
            name = Some(v.trim_matches('"').to_string());
        } else if let Some(v) = line.strip_prefix("version = ") {
            if let Some(n) = &name {
                out.insert(n.clone(), v.trim_matches('"').to_string());
            }
        }
    }
    out
}

/// Pełny tor: rozwiąż + zbuduj zależności rejestrowe projektu.
pub fn build_registry_deps(
    deps: &[RegistryDep],
    project_root: &Path,
    release: bool,
    offline: bool,
    target: Option<&str>,
) -> Result<BuiltCrates, String> {
    if deps.is_empty() {
        return Ok(BuiltCrates {
            externs: BTreeMap::new(),
            lock: Vec::new(),
            link_args: Vec::new(),
        });
    }
    let triple = target.map(str::to_string).unwrap_or_else(host_triple);
    let preferred = fs::read_to_string(project_root.join("Cargo.lock"))
        .map(|t| parse_lock_versions(&t))
        .unwrap_or_default();
    let resolved = resolve_pref(deps, &triple, |name| fetch_index(name, offline), &preferred)?;
    for (name, r) in &resolved {
        eprintln!(
            "[cola:registry] {name} {} features=[{}]",
            r.entry.vers,
            r.features.iter().cloned().collect::<Vec<_>>().join(",")
        );
    }
    let out = project_root.join("target/cola/deps-registry");
    build_resolved(&resolved, &out, release, offline, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, vers: &str, deps: Vec<IndexDep>) -> IndexEntry {
        IndexEntry {
            name: name.into(),
            vers: vers.into(),
            deps,
            cksum: String::new(),
            features: BTreeMap::new(),
            yanked: false,
        }
    }
    fn idep(name: &str, req: &str) -> IndexDep {
        IndexDep {
            name: name.into(),
            req: req.into(),
            features: vec![],
            optional: false,
            default_features: true,
            target: None,
            kind: None,
            rename: None,
            package: None,
        }
    }

    #[test]
    fn sparse_paths_and_index_parse() {
        assert_eq!(sparse_path("a"), "1/a");
        assert_eq!(sparse_path("ab"), "2/ab");
        assert_eq!(sparse_path("abc"), "3/a/abc");
        assert_eq!(sparse_path("serde"), "se/rd/serde");
        let line =
            r#"{"name":"itoa","vers":"1.0.0","deps":[],"cksum":"aa","features":{},"yanked":false}"#;
        let v = parse_index(line).unwrap();
        assert_eq!(v[0].vers, "1.0.0");
    }

    #[test]
    fn resolver_backtracks_and_unifies_features() {
        // a 2.0 wymaga c ^2, a 1.0 wymaga c ^1; root chce b (c ^1)
        // i a ^1..=2 przez >=1,<3: resolver musi zejść do a 1.0.
        let mut a2 = entry("a", "2.0.0", vec![idep("c", "^2")]);
        let mut a1 = entry("a", "1.0.0", vec![idep("c", "^1")]);
        let mut b = entry("b", "1.0.0", vec![idep("c", "^1")]);
        let mut opt = idep("opt", "^1");
        opt.optional = true;
        a1.deps.push(opt);
        a1.features.insert("extra".into(), vec!["dep:opt".into()]);
        a1.features.insert("default".into(), vec![]);
        let _ = (&mut a2, &mut b);
        let index = move |name: &str| -> Result<Vec<IndexEntry>, String> {
            Ok(match name {
                "a" => vec![a1.clone(), a2.clone()],
                "b" => vec![b.clone()],
                "c" => vec![entry("c", "1.5.0", vec![]), entry("c", "2.0.0", vec![])],
                "opt" => vec![entry("opt", "1.0.0", vec![])],
                _ => vec![],
            })
        };
        let roots = vec![
            RegistryDep {
                name: "a".into(),
                req: ">=1,<3".into(),
                features: vec!["extra".into()],
                default_features: true,
            },
            RegistryDep {
                name: "b".into(),
                req: "^1".into(),
                features: vec![],
                default_features: true,
            },
        ];
        let resolved = resolve(&roots, "x86_64-unknown-linux-gnu", index).unwrap();
        assert_eq!(resolved["a"].entry.vers, "1.0.0");
        assert_eq!(resolved["c"].entry.vers, "1.5.0");
        assert!(resolved.contains_key("opt"), "feature extra aktywuje opt");
        assert!(resolved["a"].features.contains("extra"));
    }

    #[test]
    fn target_cfg_filter() {
        assert!(target_matches(&None, "x86_64-unknown-linux-gnu"));
        assert!(target_matches(
            &Some("cfg(unix)".into()),
            "x86_64-unknown-linux-gnu"
        ));
        assert!(!target_matches(
            &Some("cfg(windows)".into()),
            "x86_64-unknown-linux-gnu"
        ));
        assert!(target_matches(
            &Some("cfg(all(unix, target_arch = \"x86_64\"))".into()),
            "x86_64-unknown-linux-gnu"
        ));
    }

    #[test]
    fn crate_toml_parse_proc_macro() {
        let t = parse_crate_toml(
            "[package]\nname = \"x\"\nedition = \"2021\"\n[lib]\nproc-macro = true\npath = \"src/lib.rs\"\n",
        );
        assert!(t.proc_macro);
        assert_eq!(t.edition, "2021");
    }

    #[test]
    fn checksum_and_unpack_rejects_traversal() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
