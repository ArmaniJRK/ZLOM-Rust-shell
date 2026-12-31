//! COLA registry: zależności zewnętrzne z crates.io bez cargo i TOML
//! po stronie użytkownika. Manifest projektu to dalej `.rdza`;
//! `Cargo.toml` pobranych crate'ów jest tylko czytany (parser
//! podzbioru), nigdy nie jest wymagany od użytkownika ani generowany.
//!
//! - Indeks sparse crates.io (`https://index.crates.io`), cache
//!   `~/.cola/registry/index`, nadpisywalny `COLA_REGISTRY_INDEX`
//!   (też `file://` dla fixture/offline mirror), pobieranie
//!   `COLA_REGISTRY_DL` (szablon `{crate}`/`{version}`).
//! - Resolver semver z backtrackingiem: jedna wersja na klasę
//!   zgodności semver (jak cargo: `base64 0.22` i `0.23` mogą
//!   współistnieć w jednym grafie, `0.22.0` z `0.22.1` już nie —
//!   wymagania w tej samej klasie unifikują się do jednej wersji),
//!   unifikacja features per wersja, zależności opcjonalne
//!   aktywowane przez features (`dep:x`, goła nazwa,
//!   `crate/feature`), default features, yanked pomijane.
//! - Dev-dependencies korzenia projektu (`dev-dependencies` w
//!   manifeście .rdza) trafiają tu z flagą `dev` tylko dla
//!   test/bench (patrz `native`); dev-dependencies pobranych
//!   crate'ów są pomijane, jak w cargo.
//! - Pobieranie `.crate`, weryfikacja SHA-256 z indeksu, bezpieczne
//!   rozpakowanie (bez `../`/symlinków) do cache źródeł.
//! - Budowa grafu przez rustc: build.rs zgodne z cargo (patrz
//!   `native::run_build_script`), proc-macro jako dylib
//!   `--crate-type proc-macro` przekazywane przez `--extern`,
//!   rlib dla zwykłych crate'ów, `--cfg feature=...`.
//!
//! Limity uczciwie: zależności target-specyficzne
//! filtrujemy po bieżącym targetcie uproszczonym dopasowaniem,
//! build-dependencies budujemy jak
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
    /// Prawdziwa nazwa crate'a w rejestrze.
    pub name: String,
    /// Lokalna nazwa w projekcie (`--extern <local>=...`); pozwala
    /// mieć dwie wersje tego samego crate'a pod dwiema nazwami,
    /// np. `base64 = "^0.22"` i `base64_new = "crates:base64@^0.23"`.
    /// Pusta = jak `name`.
    pub local: String,
    pub req: String,
    pub features: Vec<String>,
    pub default_features: bool,
    /// Dev-dependency korzenia: budowana tylko dla test/bench,
    /// extern trafia do osobnej mapy (nadpisuje zwykłą o tej samej
    /// lokalnej nazwie przy kompilacji testów/benchy).
    pub dev: bool,
}

impl RegistryDep {
    pub fn local_name(&self) -> &str {
        if self.local.is_empty() {
            &self.name
        } else {
            &self.local
        }
    }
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
        .unwrap_or_else(|| crate::home_dir().unwrap_or_default().join(".cola/registry"))
}

const MAX_INDEX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CRATE_BYTES: u64 = 512 * 1024 * 1024;

fn valid_crate_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn valid_crate_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'+'))
        && !v.contains("..")
        && crate::native::SemVer::parse(v).is_some()
}
fn valid_cksum(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Pobranie z limitem rozmiaru. Tylko https:// (redirecty wyłącznie
/// na https, bez downgrade do http) albo jawne file:// z env
/// (fixture/mirror użytkownika); inne schematy odrzucane. Wcześniej
/// reqwest podążał za redirectem https->http i czytał odpowiedź
/// bez limitu (bomba pamięci z dowolnego mirrora).
fn http_get(url: &str) -> Result<Vec<u8>, String> {
    http_get_capped(url, MAX_CRATE_BYTES)
}
fn http_get_capped(url: &str, max: u64) -> Result<Vec<u8>, String> {
    if let Some(path) = url.strip_prefix("file://") {
        let mut file = fs::File::open(path).map_err(|e| format!("cola registry: {url}: {e}"))?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cola registry: {url}: {e}"))?;
        if bytes.len() as u64 > max {
            return Err(format!("cola registry: {url} exceeds the {max}-byte limit"));
        }
        return Ok(bytes);
    }
    if !url.starts_with("https://") {
        return Err(format!(
            "cola registry: refusing non-HTTPS registry URL {url:?} (https:// or file:// only)"
        ));
    }
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent("cola/0.8 (rdza native builder)")
        .timeout(std::time::Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() == "https" {
                attempt.follow()
            } else {
                attempt.error("refusing redirect to non-HTTPS URL")
            }
        }));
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
    let mut resp = client.get(url).send().map_err(|e| {
        format!(
            "cola registry: GET {url}: {e} source={:?}",
            std::error::Error::source(&e)
        )
    })?;
    if !resp.status().is_success() {
        return Err(format!("cola registry: GET {url}: HTTP {}", resp.status()));
    }
    if resp.content_length().is_some_and(|n| n > max) {
        return Err(format!("cola registry: {url} exceeds the {max}-byte limit"));
    }
    let mut bytes = Vec::new();
    resp.by_ref()
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cola registry: {url}: {e}"))?;
    if bytes.len() as u64 > max {
        return Err(format!("cola registry: {url} exceeds the {max}-byte limit"));
    }
    Ok(bytes)
}

/// Wpisy indeksu dla crate'a; cache na dysku, `--offline` tylko cache.
pub fn fetch_index(name: &str, offline: bool) -> Result<Vec<IndexEntry>, String> {
    if !valid_crate_name(name) {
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
        match http_get_capped(&url, MAX_INDEX_BYTES) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if let Some(parent) = cache_file.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                // Zapis przez tmp+rename: symlink w cache nie
                // przekierowuje zapisu indeksu na inny plik.
                let tmp = cache_file.with_extension(format!("tmp-{}", std::process::id()));
                if fs::write(&tmp, &text).is_ok() {
                    let _ = fs::rename(&tmp, &cache_file);
                }
                text
            }
            Err(e) => fs::read_to_string(&cache_file)
                .inspect(|_| {
                    eprintln!("[cola:registry] indeks niedostępny ({e}); używam cache {name}");
                })
                .map_err(|_| e)?,
        }
    };
    let entries = parse_index(&text)?;
    // Wpis indeksu musi dotyczyć żądanego crate'a i nieść checksum:
    // podmieniony/mieszany indeks nie może podstawić innego crate'a
    // ani wersji bez SHA-256 (wcześniej pusty cksum był akceptowany).
    for e in &entries {
        if !e.name.eq_ignore_ascii_case(name) || !valid_crate_version(&e.vers) {
            return Err(format!(
                "cola registry: index entry {:?} {:?} does not match requested {name}",
                e.name, e.vers
            ));
        }
        if !valid_cksum(&e.cksum) {
            return Err(format!(
                "cola registry: index entry {name} {} has no valid SHA-256 checksum",
                e.vers
            ));
        }
        for d in &e.deps {
            if !valid_crate_name(d.crate_name()) {
                return Err(format!(
                    "cola registry: invalid dependency name {:?} in {name} {}",
                    d.crate_name(),
                    e.vers
                ));
            }
        }
    }
    Ok(entries)
}

pub fn parse_index(text: &str) -> Result<Vec<IndexEntry>, String> {
    if text.len() as u64 > MAX_INDEX_BYTES {
        return Err("cola registry: index exceeds the size limit".into());
    }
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
        if out.len() >= 100_000 {
            return Err("cola registry: index exceeds the 100000-version limit".into());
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
    let vendor = parts.get(1).copied().unwrap_or("");
    let os = parts.get(2).copied().unwrap_or("");
    let env = parts.get(3).copied().unwrap_or("");
    let (key, val) = match expr.split_once('=') {
        Some((k, v)) => (k.trim(), v.trim().trim_matches('"')),
        None => (expr, ""),
    };
    match key {
        "target_os" => os == val || (val == "macos" && os == "darwin"),
        "target_arch" => arch == val,
        "target_vendor" => vendor == val,
        "target_env" | "target_abi" => env == val,
        "target_pointer_width" => {
            val == if arch.contains("64") || arch == "aarch64" {
                "64"
            } else {
                "32"
            }
        }
        "target_endian" => {
            val == if matches!(arch, "s390x" | "powerpc" | "powerpc64" | "sparc64") {
                "big"
            } else {
                "little"
            }
        }
        // Bazowe target_feature jak w rustc dla typowych architektur
        // (np. ml-kem: cpufeatures tylko przy sse2 na x86_64).
        "target_feature" => matches!(
            (arch, val),
            ("x86_64" | "i686", "sse" | "sse2") | ("aarch64", "neon" | "fp" | "asimd")
        ),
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

/// Identyfikator węzła grafu: (nazwa crate'a, wersja). Ten sam
/// crate może wystąpić kilka razy w niezgodnych klasach semver.
pub type NodeId = (String, String);

#[derive(Debug, Clone)]
pub struct Resolved {
    pub entry: IndexEntry,
    pub features: BTreeSet<String>,
    /// Węzły zależności aktywne po features.
    pub dep_ids: Vec<NodeId>,
    /// (lokalna nazwa extern, węzeł) — przemianowane zależności
    /// i zależności na konkretną z kilku wersji crate'a.
    pub dep_externs: Vec<(String, NodeId)>,
}

/// Wynik resolvera: węzły grafu + przypisanie korzeni (w kolejności
/// wejścia `roots`, więc dev/zwykłe i przemianowane korzenie
/// wskazują właściwą wersję).
#[derive(Debug, Clone)]
pub struct Resolution {
    pub nodes: BTreeMap<NodeId, Resolved>,
    pub roots: Vec<NodeId>,
}

/// Klasa zgodności semver jak w cargo: `^1.x` zgodne w obrębie
/// major, `^0.22.x` w obrębie minor, `^0.0.x` tylko dokładny patch.
/// Dwie wersje mogą współistnieć tylko z różnych klas.
pub fn compat_key(v: &SemVer) -> (u64, u64, u64) {
    if v.major > 0 {
        (v.major, 0, 0)
    } else if v.minor > 0 {
        (0, v.minor, 0)
    } else {
        (0, 0, v.patch)
    }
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
    // Słabe zależności `dep?/feat`: feature zależności tylko gdy
    // zależność aktywuje coś innego; sama jej nie aktywuje.
    let mut weak_dep_features: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut queue: Vec<String> = wanted.iter().cloned().collect();
    while let Some(f) = queue.pop() {
        if !active.insert(f.clone()) {
            continue;
        }
        let Some(values) = entry.features.get(&f) else {
            // Implicit feature opcjonalnej zależności: indeks nie
            // wymienia jej w `features` (np. hybrid-array/ctutils),
            // a włączenie feature o nazwie zależności aktywuje ją.
            if entry.deps.iter().any(|d| d.optional && d.name == f) {
                activated.insert(f);
            }
            continue;
        };
        for v in values {
            if let Some(dep) = v.strip_prefix("dep:") {
                activated.insert(dep.to_string());
            } else if let Some((dep, feat)) = v.split_once("?/") {
                weak_dep_features
                    .entry(dep.to_string())
                    .or_default()
                    .push(feat.to_string());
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
    for (dep, feats) in weak_dep_features {
        if activated.contains(&dep) {
            dep_features.entry(dep).or_default().extend(feats);
        }
    }
    (active, activated, dep_features)
}

type SlotKey = (String, (u64, u64, u64));

#[derive(Debug, Clone)]
struct Slot {
    entry: IndexEntry,
    wanted: BTreeSet<String>,
}

/// Skąd pochodzi wymaganie: korzeń projektu albo zależność węzła
/// (indeks w `entry.deps`, stabilny przy rozszerzaniu features).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Root(usize),
    Dep(SlotKey, usize),
}

#[derive(Debug, Clone)]
struct Req {
    origin: Origin,
    name: String,
    req: String,
    features: Vec<String>,
    default_features: bool,
}

#[derive(Debug, Clone, Default)]
struct State {
    /// Jedna wybrana wersja na (crate, klasa zgodności).
    slots: BTreeMap<SlotKey, Slot>,
    assigned: BTreeMap<Origin, SlotKey>,
}

/// Wszystkie bieżące wymagania: korzenie + aktywne zależności
/// wybranych węzłów (bez dev-deps pobranych crate'ów, jak cargo).
fn collect_reqs(roots: &[RegistryDep], state: &State, triple: &str) -> Vec<Req> {
    let mut reqs: Vec<Req> = roots
        .iter()
        .enumerate()
        .map(|(i, d)| Req {
            origin: Origin::Root(i),
            name: d.name.clone(),
            req: d.req.clone(),
            features: d.features.clone(),
            default_features: d.default_features,
        })
        .collect();
    for (key, slot) in &state.slots {
        let (_, activated, dep_features) = expand_features(&slot.entry, &slot.wanted);
        for (i, d) in slot.entry.deps.iter().enumerate() {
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
            reqs.push(Req {
                origin: Origin::Dep(key.clone(), i),
                name: d.crate_name().to_string(),
                req: d.req.clone(),
                features: feats,
                default_features: d.default_features,
            });
        }
    }
    reqs
}

/// Resolver z backtrackingiem. `index` dostarcza wpisy (testowalny).
pub fn resolve<F>(roots: &[RegistryDep], triple: &str, index: F) -> Result<Resolution, String>
where
    F: FnMut(&str) -> Result<Vec<IndexEntry>, String>,
{
    resolve_pref(roots, triple, index, &BTreeMap::new())
}

/// Resolver z preferowanymi wersjami (z istniejącego Cargo.lock,
/// kilka wersji na crate): kandydat z locka próbowany jako jedyny
/// w swojej klasie, co ucina wykładniczy backtracking na dużych
/// grafach (reqwest/age), gdzie najwyższe wersje kolidują.
pub fn resolve_pref<F>(
    roots: &[RegistryDep],
    triple: &str,
    mut index: F,
    preferred: &BTreeMap<String, Vec<String>>,
) -> Result<Resolution, String>
where
    F: FnMut(&str) -> Result<Vec<IndexEntry>, String>,
{
    let mut cache: BTreeMap<String, Vec<IndexEntry>> = BTreeMap::new();
    // 8. argument to budżet kroków (ochrona przed DoS resolvera).
    #[allow(clippy::too_many_arguments)]
    fn solve<F>(
        roots: &[RegistryDep],
        mut state: State,
        triple: &str,
        cache: &mut BTreeMap<String, Vec<IndexEntry>>,
        index: &mut F,
        preferred: &BTreeMap<String, Vec<String>>,
        depth: usize,
        budget: &mut usize,
    ) -> Result<Resolution, String>
    where
        F: FnMut(&str) -> Result<Vec<IndexEntry>, String>,
    {
        // Budżet kroków: spreparowany indeks z wykładniczym
        // backtrackingiem nie może zawiesić buildera na zawsze.
        *budget = budget.saturating_sub(1);
        if *budget == 0 {
            return Err(
                "cola registry: resolver step budget exceeded (dependency graph too complex)"
                    .into(),
            );
        }
        if depth > 2048 {
            return Err("cola registry: za głęboki graf zależności".into());
        }
        // Unifikacja features: wymagania przypisane do węzła dokładają
        // mu features; nowe features mogą aktywować opcjonalne
        // zależności, więc przeliczamy wymagania do skutku.
        let reqs = loop {
            let reqs = collect_reqs(roots, &state, triple);
            let mut changed = false;
            for r in &reqs {
                let Some(key) = state.assigned.get(&r.origin) else {
                    continue;
                };
                let slot = state
                    .slots
                    .get_mut(key)
                    .ok_or("cola registry: przypisanie do nieistniejącego węzła")?;
                for f in &r.features {
                    changed |= slot.wanted.insert(f.clone());
                }
                if r.default_features {
                    changed |= slot.wanted.insert("default".into());
                }
            }
            if !changed {
                break reqs;
            }
        };
        let Some(req) = reqs
            .iter()
            .find(|r| !state.assigned.contains_key(&r.origin))
        else {
            // Wszystko przypisane: zbuduj wynik.
            let node_of = |key: &SlotKey| -> NodeId {
                let e = &state.slots[key].entry;
                (e.name.clone(), e.vers.clone())
            };
            let mut nodes = BTreeMap::new();
            for (key, slot) in &state.slots {
                let (mut active, activated, _) = expand_features(&slot.entry, &slot.wanted);
                // Cargo ustawia też cfg feature="<opcjonalna zależność>".
                active.extend(activated.iter().cloned());
                let mut dep_ids: Vec<NodeId> = Vec::new();
                let mut dep_externs: Vec<(String, NodeId)> = Vec::new();
                for r in &reqs {
                    if let Origin::Dep(owner, dep_idx) = &r.origin {
                        if owner == key {
                            let node = node_of(&state.assigned[&r.origin]);
                            if !dep_ids.contains(&node) {
                                dep_ids.push(node.clone());
                            }
                            let local = slot.entry.deps[*dep_idx].name.clone();
                            if !dep_externs.contains(&(local.clone(), node.clone())) {
                                dep_externs.push((local, node));
                            }
                        }
                    }
                }
                nodes.insert(
                    node_of(key),
                    Resolved {
                        entry: slot.entry.clone(),
                        features: active,
                        dep_ids,
                        dep_externs,
                    },
                );
            }
            let root_nodes = (0..roots.len())
                .map(|i| node_of(&state.assigned[&Origin::Root(i)]))
                .collect();
            return Ok(Resolution {
                nodes,
                roots: root_nodes,
            });
        };
        let req = req.clone();
        let parsed_req = VersionReq::parse(&req.req)?;
        // Opcje generowane leniwie w kolejności prób: klonowanie
        // stanu dla wszystkich kandydatów z góry i pobieranie
        // indeksu przy udanej unifikacji zabijało duże grafy.
        let mut last_err: Option<String> = None;
        // 1) Unifikacja: istniejąca wersja spełniająca wymaganie
        //    (najwyższa pierwsza), jak cargo.
        let mut existing: Vec<SlotKey> = state
            .slots
            .iter()
            .filter(|((name, _), slot)| {
                name == &req.name
                    && SemVer::parse(&slot.entry.vers).is_some_and(|v| parsed_req.matches(&v))
            })
            .map(|(k, _)| k.clone())
            .collect();
        existing.sort_by(|a, b| {
            SemVer::parse(&state.slots[b].entry.vers)
                .cmp(&SemVer::parse(&state.slots[a].entry.vers))
        });
        for key in existing {
            let mut st = state.clone();
            st.assigned.insert(req.origin.clone(), key);
            match solve(
                roots,
                st,
                triple,
                cache,
                index,
                preferred,
                depth + 1,
                budget,
            ) {
                Ok(done) => return Ok(done),
                Err(e) => last_err = Some(e),
            }
        }
        // 2) Nowa wersja w wolnej klasie zgodności (to daje kilka
        //    wersji tego samego crate'a w jednym grafie).
        if !cache.contains_key(&req.name) {
            let entries = index(&req.name)?;
            cache.insert(req.name.clone(), entries);
        }
        let mut candidates: Vec<IndexEntry> = cache[&req.name]
            .iter()
            .filter(|e| !e.yanked)
            .filter(|e| {
                SemVer::parse(&e.vers).is_some_and(|v| {
                    parsed_req.matches(&v)
                        && !state
                            .slots
                            .contains_key(&(req.name.clone(), compat_key(&v)))
                })
            })
            .cloned()
            .collect();
        candidates.sort_by_key(|e| SemVer::parse(&e.vers).unwrap());
        candidates.reverse();
        if let Some(pref) = preferred.get(&req.name) {
            // Wersja z locka spełnia wymagania: tylko ona (w swojej
            // klasie), bez backtrackingu po pozostałych.
            if candidates.iter().any(|e| pref.contains(&e.vers)) {
                candidates.retain(|e| pref.contains(&e.vers));
            }
        }
        for cand in candidates {
            let v = SemVer::parse(&cand.vers).unwrap();
            let key: SlotKey = (req.name.clone(), compat_key(&v));
            let mut wanted: BTreeSet<String> = req.features.iter().cloned().collect();
            if req.default_features {
                wanted.insert("default".into());
            }
            let mut st = state.clone();
            st.slots.insert(
                key.clone(),
                Slot {
                    entry: cand,
                    wanted,
                },
            );
            st.assigned.insert(req.origin.clone(), key);
            match solve(
                roots,
                st,
                triple,
                cache,
                index,
                preferred,
                depth + 1,
                budget,
            ) {
                Ok(done) => return Ok(done),
                Err(e) => last_err = Some(e),
            }
        }
        match last_err {
            Some(e) => Err(e),
            None => {
                let chosen: Vec<String> = state
                    .slots
                    .iter()
                    .filter(|((name, _), _)| name == &req.name)
                    .map(|(_, slot)| slot.entry.vers.clone())
                    .collect();
                Err(format!(
                    "cola registry: żadna wersja {} nie spełnia wymagania {:?}{}",
                    req.name,
                    req.req,
                    if chosen.is_empty() {
                        String::new()
                    } else {
                        format!(" (wybrane w grafie: {})", chosen.join(", "))
                    }
                ))
            }
        }
    }
    let mut budget = 500_000usize;
    solve(
        roots,
        State::default(),
        triple,
        &mut cache,
        &mut index,
        preferred,
        0,
        &mut budget,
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
    if !valid_crate_name(&entry.name) || !valid_crate_version(&entry.vers) {
        return Err(format!(
            "cola registry: invalid crate name/version {:?} {:?}",
            entry.name, entry.vers
        ));
    }
    if !valid_cksum(&entry.cksum) {
        return Err(format!(
            "cola registry: {} {} has no valid SHA-256 checksum in index; refusing unverified download",
            entry.name, entry.vers
        ));
    }
    let dir = registry_cache()
        .join("src")
        .join(format!("{}-{}", entry.name, entry.vers));
    // Cache źródeł jest ważny tylko ze stemplem checksumy zgodnym
    // z indeksem: wcześniej sam istniejący Cargo.toml wystarczał,
    // więc zatruty/podmieniony cache nigdy nie był rewalidowany.
    // --offline przyjmuje też legacy cache bez stempla (jawny wybór).
    let stamp_ok = fs::read_to_string(dir.join(".cola-cksum"))
        .map(|s| s.trim().eq_ignore_ascii_case(&entry.cksum))
        .unwrap_or(false);
    if dir.join("Cargo.toml").is_file() && (stamp_ok || offline) {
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
    if sum != entry.cksum.to_ascii_lowercase() {
        return Err(format!(
            "cola registry: checksum {} {} nie zgadza się z indeksem ({} != {})",
            entry.name, entry.vers, sum, entry.cksum
        ));
    }
    unpack_crate(&bytes, &dir)?;
    let _ = fs::write(dir.join(".cola-cksum"), format!("{}\n", entry.cksum));
    Ok(dir)
}

const MAX_CRATE_ENTRIES: usize = 100_000;
const MAX_CRATE_EXTRACTED: u64 = 512 * 1024 * 1024;
const MAX_CRATE_FILE: u64 = 256 * 1024 * 1024;

pub fn unpack_crate(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let gz = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(gz);
    let parent = dest.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    // Unikalny katalog tymczasowy tworzony create_dir: przewidywalny
    // .unpack-<pid> + remove_dir_all pozwalał podstawić symlink.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = parent.join(format!(".unpack-{}-{nonce}", std::process::id()));
    fs::create_dir(&tmp).map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        let mut count = 0usize;
        let mut total: u64 = 0;
        let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
        for entry in archive.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            count += 1;
            if count > MAX_CRATE_ENTRIES {
                return Err("cola registry: .crate exceeds the entry limit".into());
            }
            let path = entry.path().map_err(|e| e.to_string())?.into_owned();
            // Odrzuć traversal i absolutne; symlinki/hardlinki pomijamy.
            if path.is_absolute()
                || path.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir
                            | std::path::Component::RootDir
                            | std::path::Component::Prefix(_)
                    )
                })
                || path.components().count() > 64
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
            if !kind.is_dir() && !kind.is_file() {
                return Err(format!(
                    "cola registry: niedozwolony typ wpisu w .crate: {}",
                    path.display()
                ));
            }
            // Pierwszy komponent to katalog name-version.
            let rel: PathBuf = path
                .components()
                .skip(1)
                .filter(|c| matches!(c, std::path::Component::Normal(_)))
                .collect();
            if rel.as_os_str().is_empty() {
                continue;
            }
            if kind.is_file() && !seen.insert(rel.clone()) {
                return Err(format!(
                    "cola registry: duplicate file in .crate: {}",
                    rel.display()
                ));
            }
            let out = tmp.join(&rel);
            if kind.is_dir() {
                fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            } else {
                let size = entry.header().size().unwrap_or(0);
                if size > MAX_CRATE_FILE {
                    return Err(format!(
                        "cola registry: file {} exceeds the per-file limit",
                        rel.display()
                    ));
                }
                total = total.saturating_add(size);
                if total > MAX_CRATE_EXTRACTED {
                    return Err(
                        "cola registry: .crate extracted size exceeds the limit (decompression bomb?)"
                            .into(),
                    );
                }
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                // Strumieniowo z limitem, nie read_to_end całości.
                let mut file = fs::File::create(&out).map_err(|e| e.to_string())?;
                let written =
                    std::io::copy(&mut entry.by_ref().take(MAX_CRATE_FILE + 1), &mut file)
                        .map_err(|e| e.to_string())?;
                if written > MAX_CRATE_FILE || written != size {
                    return Err(format!(
                        "cola registry: file {} size mismatch in .crate",
                        rel.display()
                    ));
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if dest
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        let _ = fs::remove_dir_all(&tmp);
        return Err("cola registry: cache destination is a symlink".into());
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
    pub links: Option<String>,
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
            ("package", "links") => out.links = Some(sval),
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
    /// Externy zwykłych zależności korzenia: lokalna nazwa -> artefakt.
    pub externs: BTreeMap<String, PathBuf>,
    /// Externy dev-dependencies korzenia (tylko test/bench).
    pub dev_externs: BTreeMap<String, PathBuf>,
    /// Katalogi wszystkich artefaktów grafu (`-L dependency=`):
    /// rustc szuka przechodnich zależności po metadanych, ale
    /// przechodnie crate'y NIE są externami korzenia.
    pub dependency_dirs: Vec<PathBuf>,
    pub lock: Vec<(String, String, String)>,
    pub link_args: Vec<String>,
}

/// Jeden crate grafu rejestru: cache albo build script + rustc.
/// Zwraca (artefakt, link_args z build scripta).
#[allow(clippy::too_many_arguments)]
fn build_one_crate(
    id: &NodeId,
    r: &Resolved,
    artifacts: &BTreeMap<NodeId, PathBuf>,
    out_root: &Path,
    release: bool,
    offline: bool,
    target: Option<&str>,
) -> Result<(PathBuf, Vec<String>), String> {
    let (name, vers) = id;
    let src = download_crate(&r.entry, offline)?;
    let toml_text = fs::read_to_string(src.join("Cargo.toml"))
        .map_err(|e| format!("cola registry: {name}: brak Cargo.toml: {e}"))?;
    let toml = parse_crate_toml(&toml_text);
    let lib_rel = toml.lib_path.clone().unwrap_or_else(|| "src/lib.rs".into());
    // Ścieżki z Cargo.toml pobranego crate'a nie mogą wychodzić
    // poza jego katalog (lib/build wskazujące dowolny plik).
    let safe_rel = |rel: &str| {
        !rel.is_empty()
            && !Path::new(rel).is_absolute()
            && Path::new(rel).components().all(|c| {
                matches!(
                    c,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            })
    };
    if !safe_rel(&lib_rel) {
        return Err(format!(
            "cola registry: {name}: invalid lib path {lib_rel:?}"
        ));
    }
    let lib_src = src.join(&lib_rel);
    if !lib_src.is_file() {
        return Err(format!(
            "cola registry: {name} {vers}: brak lib {lib_rel} (crate tylko bin?)"
        ));
    }
    let crate_name = toml
        .lib_name
        .clone()
        .unwrap_or_else(|| name.replace('-', "_"));
    if crate_name.is_empty()
        || !crate_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !matches!(toml.edition.as_str(), "2015" | "2018" | "2021" | "2024")
    {
        return Err(format!(
            "cola registry: {name}: invalid lib name/edition in Cargo.toml"
        ));
    }
    // Hash grafu zależności w nazwie artefaktu: ten sam crate
    // w grafie z dev-dependencies i bez nich może linkować
    // inne wersje zależności (tar: rustix 0.38 vs 1.1) —
    // wspólny plik dawał E0460 possibly newer version.
    let graph_hash = sha256_hex(
        format!(
            "{:?}|{:?}",
            r.dep_ids,
            r.dep_externs
                .iter()
                .map(|(local, node)| format!("{local}={}@{}", node.0, node.1))
                .collect::<Vec<_>>()
        )
        .as_bytes(),
    )[..8]
        .to_string();
    let artifact = if toml.proc_macro {
        out_root.join(format!("lib{crate_name}-{vers}-{graph_hash}.so"))
    } else {
        out_root.join(format!("lib{crate_name}-{vers}-{graph_hash}.rlib"))
    };
    // Cache artefaktu: stamp z wersją rustc, features,
    // targetem, profilem i checksumą źródła. Trafienie =
    // bez build scripta i rustc (link_args z cache).
    let cache_file = artifact.with_extension("cola-cache");
    let stamp = sha256_hex(
        format!(
            "{}|{name}@{vers}|{:?}|{:?}|{release}|{}|{}|{graph_hash}",
            crate::native::rustc_version(),
            r.features,
            target,
            r.entry.cksum,
            toml.edition
        )
        .as_bytes(),
    );
    if artifact.is_file() {
        if let Ok(cache) = fs::read_to_string(&cache_file) {
            let mut lines = cache.lines();
            if lines.next() == Some(stamp.as_str()) {
                let cached_link: Vec<String> = lines
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect();
                // Zatruty cache artefaktu nie może wstrzyknąć flag
                // rustc (np. -Clinker=) przez link_args.
                if cached_link.iter().all(|a| crate::native::valid_link_arg(a)) {
                    return Ok((artifact, cached_link));
                }
            }
        }
    }
    let mut link_args: Vec<String> = Vec::new();
    // Build script zgodny z cargo (env + dyrektywy).
    let build_out = out_root.join(format!("{name}-{vers}-build-out"));
    fs::create_dir_all(&build_out).map_err(|e| e.to_string())?;
    if let Some(b) = &toml.build_script {
        if !safe_rel(b) {
            return Err(format!(
                "cola registry: {name}: invalid build script path {b:?}"
            ));
        }
    }
    let script_path = toml.build_script.as_ref().map(|b| src.join(b)).or_else(|| {
        let p = src.join("build.rs");
        p.is_file().then_some(p)
    });
    let mut script_args: Vec<String> = Vec::new();
    let mut script_env: Vec<(String, String)> = Vec::new();
    if let Some(script) = script_path {
        let dep_externs: BTreeMap<String, PathBuf> = r
            .dep_externs
            .iter()
            .filter_map(|(local, node)| {
                artifacts
                    .get(node)
                    .map(|p| (local.replace('-', "_"), p.clone()))
            })
            .collect();
        let output = run_build_script(
            &script,
            &src,
            name,
            vers,
            &toml.edition,
            &build_out,
            release,
            target,
            &r.features,
            &dep_externs,
            toml.links.as_deref(),
        )?;
        script_args = output.rustc_args;
        // cargo:rustc-env z build.rs (np. mime_guess:
        // MIME_TYPES_GENERATED_PATH dla include!(env!(...))).
        script_env = output.env;
        link_args.extend(output.link_args);
    }
    // Metadane rozróżniające wersje (i zestawy features) tego
    // samego crate'a w jednym grafie linkowania.
    let metadata = sha256_hex(
        format!(
            "{name}@{vers}:{}",
            r.features.iter().cloned().collect::<Vec<_>>().join(",")
        )
        .as_bytes(),
    )[..16]
        .to_string();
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
        "-C".into(),
        format!("metadata={metadata}"),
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
    if toml.proc_macro {
        // Jak cargo: gołe `--extern proc_macro` (bez ścieżki)
        // wpuszcza crate proc_macro do extern prelude.
        args.push("--extern".into());
        args.push("proc_macro".into());
    }
    for (local, node) in &r.dep_externs {
        if let Some(p) = artifacts.get(node) {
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
        "[cola:registry] rustc {name} {vers} ({})",
        if toml.proc_macro {
            "proc-macro"
        } else {
            "rlib"
        }
    );
    // rustc ładuje proc-macro zależności (obcy kod): ten sam
    // sandbox co build.rs, zapis do out_root, env filtrowane.
    let mut env: Vec<(String, String)> = script_env.clone();
    env.extend([
        ("OUT_DIR".into(), build_out.to_string_lossy().into_owned()),
        ("CARGO_PKG_NAME".into(), name.to_string()),
        ("CARGO_PKG_VERSION".into(), vers.to_string()),
        (
            "CARGO_PKG_VERSION_MAJOR".into(),
            vers.split('.').next().unwrap_or("0").to_string(),
        ),
        (
            "CARGO_PKG_VERSION_MINOR".into(),
            vers.split('.').nth(1).unwrap_or("0").to_string(),
        ),
        (
            "CARGO_PKG_VERSION_PATCH".into(),
            vers.split('.')
                .nth(2)
                .unwrap_or("0")
                .split('-')
                .next()
                .unwrap_or("0")
                .to_string(),
        ),
        (
            "CARGO_PKG_VERSION_PRE".into(),
            vers.split_once('-')
                .map(|(_, pre)| pre)
                .unwrap_or("")
                .to_string(),
        ),
        (
            "CARGO_MANIFEST_DIR".into(),
            src.to_string_lossy().into_owned(),
        ),
    ]);
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec = crate::sandbox::SandboxSpec::new(
        mode,
        out_root,
        Some(std::time::Duration::from_secs(3600)),
    );
    let status = crate::sandbox::run(
        &spec,
        &crate::native::toolchain_tool("rustc"),
        &args,
        &src,
        &env,
        &format!("cola registry rustc {name}"),
    )?;
    if !status.success() {
        return Err(format!(
            "cola registry: crate {name} {vers} nie kompiluje się natywnie"
        ));
    }
    let cache_tmp = cache_file.with_extension(format!("cola-cache-tmp-{}", std::process::id()));
    if fs::write(&cache_tmp, format!("{stamp}\n{}", link_args.join("\n"))).is_ok() {
        let _ = fs::rename(&cache_tmp, &cache_file);
    }
    Ok((artifact, link_args))
}

/// Buduje rozwiązane crate'y w kolejności zależności przez rustc.
/// `out_root`: katalog artefaktów (target/cola/deps-registry).
/// Artefakty i `-C metadata` są per (crate, wersja, features), więc
/// dwie wersje tego samego crate'a linkują się w jeden graf bez
/// kolizji nazw plików ani metadanych rlib.
pub fn build_resolved(
    resolution: &Resolution,
    roots: &[RegistryDep],
    out_root: &Path,
    release: bool,
    offline: bool,
    target: Option<&str>,
) -> Result<BuiltCrates, String> {
    let resolved = &resolution.nodes;
    // Kolejność topologiczna.
    let mut order: Vec<NodeId> = Vec::new();
    let mut state: BTreeMap<NodeId, u8> = BTreeMap::new();
    fn visit(
        id: &NodeId,
        resolved: &BTreeMap<NodeId, Resolved>,
        state: &mut BTreeMap<NodeId, u8>,
        order: &mut Vec<NodeId>,
    ) -> Result<(), String> {
        match state.get(id).copied().unwrap_or(0) {
            2 => return Ok(()),
            1 => {
                return Err(format!(
                    "cola registry: cykl zależności przy {} {}",
                    id.0, id.1
                ))
            }
            _ => {}
        }
        state.insert(id.clone(), 1);
        if let Some(r) = resolved.get(id) {
            for dep in &r.dep_ids {
                if resolved.contains_key(dep) {
                    visit(dep, resolved, state, order)?;
                }
            }
        }
        state.insert(id.clone(), 2);
        order.push(id.clone());
        Ok(())
    }
    for id in resolved.keys() {
        visit(id, resolved, &mut state, &mut order)?;
    }
    fs::create_dir_all(out_root).map_err(|e| e.to_string())?;
    let out_root_owned = out_root
        .canonicalize()
        .unwrap_or_else(|_| out_root.to_path_buf());
    let out_root = &out_root_owned;
    let mut artifacts: BTreeMap<NodeId, PathBuf> = BTreeMap::new();
    let mut lock = Vec::new();
    let mut link_args = Vec::new();
    // Poziomy topologiczne budowane równolegle (COLA_JOBS).
    let mut depth: BTreeMap<NodeId, usize> = BTreeMap::new();
    for id in &order {
        let d = resolved[id]
            .dep_ids
            .iter()
            .filter_map(|dep| depth.get(dep))
            .map(|d| d + 1)
            .max()
            .unwrap_or(0);
        depth.insert(id.clone(), d);
    }
    let max_depth = depth.values().copied().max().unwrap_or(0);
    let parallelism = std::env::var("COLA_JOBS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .min(8)
        });
    for level in 0..=max_depth {
        let ids: Vec<&NodeId> = order
            .iter()
            .filter(|id| depth.get(*id).copied().unwrap_or(0) == level)
            .collect();
        for chunk in ids.chunks(parallelism.max(1)) {
            let snapshot = artifacts.clone();
            let results: Vec<Result<(PathBuf, Vec<String>), String>> =
                std::thread::scope(|scope| {
                    let handles: Vec<_> = chunk
                        .iter()
                        .map(|id| {
                            let r = &resolved[*id];
                            let snapshot = &snapshot;
                            scope.spawn(move || {
                                build_one_crate(id, r, snapshot, out_root, release, offline, target)
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| {
                            h.join()
                                .unwrap_or_else(|_| Err("cola registry: wątek rustc padł".into()))
                        })
                        .collect()
                });
            for (id, result) in chunk.iter().zip(results) {
                let (artifact, mut links) = result?;
                link_args.append(&mut links);
                artifacts.insert((*id).clone(), artifact);
                lock.push((
                    id.0.clone(),
                    id.1.clone(),
                    format!("crates.io:{}", resolved[*id].entry.cksum),
                ));
            }
        }
    }
    let mut externs = BTreeMap::new();
    let mut dev_externs = BTreeMap::new();
    for (dep, node) in roots.iter().zip(&resolution.roots) {
        if let Some(p) = artifacts.get(node) {
            let map = if dep.dev {
                &mut dev_externs
            } else {
                &mut externs
            };
            map.insert(dep.local_name().replace('-', "_"), p.clone());
        }
    }
    Ok(BuiltCrates {
        externs,
        dev_externs,
        dependency_dirs: if artifacts.is_empty() {
            Vec::new()
        } else {
            vec![out_root.to_path_buf()]
        },
        lock,
        link_args,
    })
}

/// Wersje z Cargo.lock (preferencje resolvera, nie źródło prawdy);
/// kilka wersji na crate, jak w locku przy zdublowanych crate'ach.
pub fn parse_lock_versions(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            name = None;
        } else if let Some(v) = line.strip_prefix("name = ") {
            name = Some(v.trim_matches('"').to_string());
        } else if let Some(v) = line.strip_prefix("version = ") {
            if let Some(n) = &name {
                let vers = v.trim_matches('"').to_string();
                let list = out.entry(n.clone()).or_default();
                if !list.contains(&vers) {
                    list.push(vers);
                }
            }
        }
    }
    out
}

/// Pełny tor: rozwiąż + zbuduj zależności rejestrowe projektu.
/// Korzenie z flagą `dev` (dev-dependencies) są rozwiązywane w tym
/// samym grafie co zwykłe (unifikacja jak w cargo), ale ich externy
/// wracają osobno; wywołujący dokłada je tylko dla test/bench.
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
            dev_externs: BTreeMap::new(),
            dependency_dirs: Vec::new(),
            lock: Vec::new(),
            link_args: Vec::new(),
        });
    }
    let triple = target.map(str::to_string).unwrap_or_else(host_triple);
    let mut preferred = fs::read_to_string(project_root.join("Cargo.lock"))
        .map(|t| parse_lock_versions(&t))
        .unwrap_or_default();
    // cola.lock.rdza też jest źródłem preferencji (wcześniej był
    // tylko zapisywany, więc wersje pływały mimo lockfile'a).
    if let Ok(text) = fs::read_to_string(project_root.join("cola.lock.rdza")) {
        for (name, versions) in crate::native::parse_cola_lock_versions(&text) {
            let list = preferred.entry(name).or_default();
            for v in versions {
                if !list.contains(&v) {
                    list.push(v);
                }
            }
        }
    }
    let resolution = resolve_pref(deps, &triple, |name| fetch_index(name, offline), &preferred)?;
    for ((name, vers), r) in &resolution.nodes {
        eprintln!(
            "[cola:registry] {name} {vers} features=[{}]",
            r.features.iter().cloned().collect::<Vec<_>>().join(",")
        );
    }
    let out = project_root.join("target/cola/deps-registry");
    build_resolved(&resolution, deps, &out, release, offline, target)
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

    fn root(name: &str, req: &str) -> RegistryDep {
        RegistryDep {
            name: name.into(),
            local: name.into(),
            req: req.into(),
            features: vec![],
            default_features: true,
            dev: false,
        }
    }

    #[test]
    fn resolver_multiple_versions_and_feature_unification() {
        // base64 0.22 i 0.23 w jednym grafie (jak rdza: rdza/reqwest
        // na 0.22, age/hyper-util na 0.23), a do tego przemianowany
        // korzeń dev na 0.23 i feature aktywujący opcjonalną zależność.
        let mut a = entry("a", "1.0.0", vec![idep("base64", "^0.22")]);
        let mut opt = idep("opt", "^1");
        opt.optional = true;
        a.deps.push(opt);
        a.features.insert("extra".into(), vec!["dep:opt".into()]);
        a.features.insert("default".into(), vec![]);
        let b = entry("b", "1.0.0", vec![idep("base64", "^0.23"), idep("a", "^1")]);
        // b dokłada a feature extra już po wybraniu a przez korzeń:
        // resolver musi aktywować opt mimo późnej unifikacji.
        let mut b = b;
        b.deps[1].features = vec!["extra".into()];
        let index = move |name: &str| -> Result<Vec<IndexEntry>, String> {
            Ok(match name {
                "a" => vec![a.clone()],
                "b" => vec![b.clone()],
                "base64" => vec![
                    entry("base64", "0.22.1", vec![]),
                    entry("base64", "0.22.0", vec![]),
                    entry("base64", "0.23.1", vec![]),
                ],
                "opt" => vec![entry("opt", "1.0.0", vec![])],
                _ => vec![],
            })
        };
        let mut dev_root = root("base64", "^0.23");
        dev_root.local = "base64_new".into();
        dev_root.dev = true;
        let roots = vec![root("a", "^1"), root("b", "^1"), dev_root];
        let res = resolve(&roots, "x86_64-unknown-linux-gnu", index).unwrap();
        let b64: Vec<&String> = res
            .nodes
            .keys()
            .filter(|(n, _)| n == "base64")
            .map(|(_, v)| v)
            .collect();
        assert_eq!(b64, ["0.22.1", "0.23.1"], "obie wersje base64 w grafie");
        assert_eq!(res.roots[2], ("base64".into(), "0.23.1".into()));
        // a wskazuje 0.22, b wskazuje 0.23 — externy per węzeł.
        let a_node = &res.nodes[&("a".into(), "1.0.0".into())];
        assert!(a_node
            .dep_externs
            .contains(&("base64".into(), ("base64".into(), "0.22.1".into()))));
        let b_node = &res.nodes[&("b".into(), "1.0.0".into())];
        assert!(b_node
            .dep_externs
            .contains(&("base64".into(), ("base64".into(), "0.23.1".into()))));
        // Późna unifikacja features aktywowała opt.
        assert!(res.nodes.contains_key(&("opt".into(), "1.0.0".into())));
        assert!(a_node.features.contains("extra"));
        assert!(a_node
            .dep_externs
            .contains(&("opt".into(), ("opt".into(), "1.0.0".into()))));
    }

    #[test]
    fn resolver_unifies_same_compat_class_and_backtracks() {
        // Ta sama klasa zgodności = jedna wersja; konflikt dokładnej
        // wersji wymusza backtracking z 1.5.0 do 1.0.0.
        let x = entry("x", "1.0.0", vec![idep("c", "=1.0.0")]);
        let index = move |name: &str| -> Result<Vec<IndexEntry>, String> {
            Ok(match name {
                "x" => vec![x.clone()],
                "c" => vec![entry("c", "1.0.0", vec![]), entry("c", "1.5.0", vec![])],
                _ => vec![],
            })
        };
        let roots = vec![root("x", "^1"), root("c", "^1")];
        let res = resolve(&roots, "x86_64-unknown-linux-gnu", index).unwrap();
        let cs: Vec<&String> = res
            .nodes
            .keys()
            .filter(|(n, _)| n == "c")
            .map(|(_, v)| v)
            .collect();
        assert_eq!(cs, ["1.0.0"], "jedna wersja c po backtrackingu");
        assert_eq!(res.roots[1], ("c".into(), "1.0.0".into()));
    }

    #[test]
    fn resolver_preferred_lock_versions_multiple() {
        // Cargo.lock z dwiema wersjami base64 wygrywa z wyższymi
        // patchami z indeksu, osobno w każdej klasie.
        let index = |name: &str| -> Result<Vec<IndexEntry>, String> {
            Ok(match name {
                "base64" => vec![
                    entry("base64", "0.22.1", vec![]),
                    entry("base64", "0.22.9", vec![]),
                    entry("base64", "0.23.1", vec![]),
                    entry("base64", "0.23.9", vec![]),
                ],
                _ => vec![],
            })
        };
        let preferred = parse_lock_versions(
            "[[package]]\nname = \"base64\"\nversion = \"0.22.1\"\n\n\
             [[package]]\nname = \"base64\"\nversion = \"0.23.1\"\n",
        );
        assert_eq!(preferred["base64"], ["0.22.1", "0.23.1"]);
        let roots = vec![root("base64", "^0.22"), root("base64", "^0.23")];
        let res = resolve_pref(&roots, "x86_64-unknown-linux-gnu", index, &preferred).unwrap();
        assert_eq!(res.roots[0].1, "0.22.1");
        assert_eq!(res.roots[1].1, "0.23.1");
        // Klasy zgodności: 0.22.x razem, 0.23 osobno, 1.x razem.
        let v = |s: &str| compat_key(&SemVer::parse(s).unwrap());
        assert_eq!(v("0.22.0"), v("0.22.9"));
        assert_ne!(v("0.22.1"), v("0.23.1"));
        assert_eq!(v("1.0.0"), v("1.9.9"));
        assert_ne!(v("0.0.3"), v("0.0.4"));
    }

    #[test]
    fn resolver_implicit_feature_and_weak_dep() {
        // hybrid-array: feature ctutils nie ma w indeksie, jest
        // implicit feature opcjonalnej zależności. Słaba zależność
        // opt?/extra nie aktywuje opt, dokłada mu feature dopiero
        // gdy opt włączy coś innego.
        let mut a = entry("a", "1.0.0", vec![]);
        for name in ["ctutils", "opt", "realdep"] {
            let mut d = idep(name, "^1");
            d.optional = true;
            a.deps.push(d);
        }
        a.features.insert(
            "default".into(),
            vec!["opt?/extra".into(), "dep:realdep".into()],
        );
        let index = move |name: &str| -> Result<Vec<IndexEntry>, String> {
            Ok(match name {
                "a" => vec![a.clone()],
                _ => vec![entry(name, "1.0.0", vec![])],
            })
        };
        let mut r = root("a", "^1");
        r.features = vec!["ctutils".into()];
        let res = resolve(&[r], "x86_64-unknown-linux-gnu", index.clone()).unwrap();
        assert!(
            res.nodes.contains_key(&("ctutils".into(), "1.0.0".into())),
            "implicit feature aktywuje ctutils"
        );
        assert!(
            !res.nodes.contains_key(&("opt".into(), "1.0.0".into())),
            "słaba zależność nie aktywuje opt"
        );
        assert!(res.nodes.contains_key(&("realdep".into(), "1.0.0".into())));
        // Z opt włączonym wprost słaba zależność dokłada mu extra.
        let mut r = root("a", "^1");
        r.features = vec!["opt".into()];
        let res = resolve(&[r], "x86_64-unknown-linux-gnu", index).unwrap();
        let opt = &res.nodes[&("opt".into(), "1.0.0".into())];
        assert!(
            opt.features.contains("extra"),
            "opt?/extra: {:?}",
            opt.features
        );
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
        assert!(target_matches(
            &Some(
                "cfg(all(any(target_arch = \"x86\", target_arch = \"x86_64\"), target_feature = \"sse2\"))"
                    .into()
            ),
            "x86_64-unknown-linux-gnu"
        ));
        assert!(!target_matches(
            &Some("cfg(target_feature = \"avx2\")".into()),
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
        assert!(http_get_capped("http://example.test/x.crate", 10).is_err());
        assert!(!valid_cksum(""));
        assert!(valid_cksum(&"a".repeat(64)));
        // .crate z traversal i duplikatem jest odrzucany.
        let make = |entries: &[(&str, &[u8])]| -> Vec<u8> {
            let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            let mut builder = tar::Builder::new(enc);
            for (path, data) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o644);
                // Surowa nazwa w nagłówku: Builder::append_data sam
                // odrzuca `..`, a test ma sprawdzić nasz unpack.
                header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
                header.set_cksum();
                builder.append(&header, *data).unwrap();
            }
            builder.into_inner().unwrap().finish().unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let evil = make(&[("x-1.0.0/../../evil.txt", b"x")]);
        assert!(unpack_crate(&evil, &dir.path().join("x")).is_err());
        let dup = make(&[("x-1.0.0/a.txt", b"1"), ("x-1.0.0/a.txt", b"2")]);
        assert!(unpack_crate(&dup, &dir.path().join("y")).is_err());
        let good = make(&[("x-1.0.0/Cargo.toml", b"[package]")]);
        unpack_crate(&good, &dir.path().join("z")).unwrap();
        assert!(dir.path().join("z/Cargo.toml").is_file());
    }
}
