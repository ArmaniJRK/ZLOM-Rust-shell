//! Rdzeń Rust ZLOM-DB: model danych, plik `db.rdza`, blokada,
//! zapisy atomowe i transakcje (mutacja zapisuje się tylko w całości).

use crate::json::{self, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const FORMAT: &str = "zlom-db";
pub const FORMAT_VERSION: i64 = 1;
pub const DEFAULT_NS: &str = "default";
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_KEY: usize = 512;
const MAX_VALUE: usize = 1024 * 1024;
const HISTORY_CAP: usize = 1000;

pub type Result<T> = std::result::Result<T, String>;

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Nazwy przestrzeni/tabel/usług: litery, cyfry, `_`, `-`, `.`
/// (bez `/`, `..` i pustych) — bezpieczne też jako składnik ścieżki.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn check_name(kind: &str, name: &str) -> Result<()> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(format!(
            "zła nazwa ({kind}): {name:?} (dozwolone: litery, cyfry, _ - .)"
        ))
    }
}

fn check_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > MAX_KEY || key.contains('\0') {
        Err(format!("zły klucz: {key:?} (1..={MAX_KEY} bajtów)"))
    } else {
        Ok(())
    }
}

fn check_value(value: &str) -> Result<()> {
    if value.len() > MAX_VALUE {
        Err(format!("wartość za duża (limit {MAX_VALUE} bajtów)"))
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    pub id: String,
    pub fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Service {
    pub name: String,
    pub address: String,
    pub description: String,
    pub updated: i64,
}

/// Przestrzeń nazw aplikacji: własne klucze, tabele/kolekcje i config.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Namespace {
    pub kv: BTreeMap<String, String>,
    pub tables: BTreeMap<String, BTreeMap<String, Record>>,
    pub config: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub ts: i64,
    pub op: String,
    pub namespace: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Db {
    pub namespaces: BTreeMap<String, Namespace>,
    /// Config globalny (wspólny dla aplikacji).
    pub config: BTreeMap<String, String>,
    /// Rejestr usług (nazwa -> adres/opis).
    pub services: BTreeMap<String, Service>,
    pub history: Vec<HistoryEntry>,
}

impl Default for Db {
    fn default() -> Self {
        let mut namespaces = BTreeMap::new();
        namespaces.insert(DEFAULT_NS.to_string(), Namespace::default());
        Db {
            namespaces,
            config: BTreeMap::new(),
            services: BTreeMap::new(),
            history: Vec::new(),
        }
    }
}

impl Db {
    fn log(&mut self, op: &str, ns: &str, detail: &str) {
        self.history.push(HistoryEntry {
            ts: now_secs(),
            op: op.to_string(),
            namespace: ns.to_string(),
            detail: detail.to_string(),
        });
        if self.history.len() > HISTORY_CAP {
            let drop = self.history.len() - HISTORY_CAP;
            self.history.drain(..drop);
        }
    }

    fn ns_mut(&mut self, ns: &str) -> Result<&mut Namespace> {
        check_name("przestrzeń", ns)?;
        Ok(self.namespaces.entry(ns.to_string()).or_default())
    }
    fn ns_ref(&self, ns: &str) -> Option<&Namespace> {
        self.namespaces.get(ns)
    }

    // ---- przestrzenie nazw ----
    pub fn create_namespace(&mut self, ns: &str) -> Result<bool> {
        check_name("przestrzeń", ns)?;
        if self.namespaces.contains_key(ns) {
            return Ok(false);
        }
        self.namespaces.insert(ns.to_string(), Namespace::default());
        self.log("ns.create", ns, "");
        Ok(true)
    }
    pub fn delete_namespace(&mut self, ns: &str) -> Result<bool> {
        if ns == DEFAULT_NS {
            return Err("nie można usunąć przestrzeni default".into());
        }
        let existed = self.namespaces.remove(ns).is_some();
        if existed {
            self.log("ns.delete", ns, "");
        }
        Ok(existed)
    }
    pub fn list_namespaces(&self) -> Vec<String> {
        self.namespaces.keys().cloned().collect()
    }

    // ---- key-value ----
    pub fn set(&mut self, ns: &str, key: &str, value: &str) -> Result<Option<String>> {
        check_key(key)?;
        check_value(value)?;
        let old = self
            .ns_mut(ns)?
            .kv
            .insert(key.to_string(), value.to_string());
        self.log("set", ns, key);
        Ok(old)
    }
    pub fn get(&self, ns: &str, key: &str) -> Option<String> {
        self.ns_ref(ns)?.kv.get(key).cloned()
    }
    pub fn delete(&mut self, ns: &str, key: &str) -> Result<bool> {
        check_name("przestrzeń", ns)?;
        let existed = self
            .namespaces
            .get_mut(ns)
            .map(|n| n.kv.remove(key).is_some())
            .unwrap_or(false);
        if existed {
            self.log("delete", ns, key);
        }
        Ok(existed)
    }
    pub fn list(&self, ns: &str, prefix: Option<&str>) -> Vec<(String, String)> {
        let Some(n) = self.ns_ref(ns) else {
            return Vec::new();
        };
        n.kv.iter()
            .filter(|(k, _)| prefix.map(|p| k.starts_with(p)).unwrap_or(true))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
    /// Szuka wzorca (podnapis, bez rozróżniania wielkości liter)
    /// w kluczach i wartościach kv oraz w polach rekordów tabel.
    pub fn search(&self, ns: &str, pattern: &str) -> Vec<String> {
        let pat = pattern.to_lowercase();
        let mut out = Vec::new();
        let Some(n) = self.ns_ref(ns) else {
            return out;
        };
        for (k, v) in &n.kv {
            if k.to_lowercase().contains(&pat) || v.to_lowercase().contains(&pat) {
                out.push(format!("{k}={v}"));
            }
        }
        for (table, records) in &n.tables {
            for rec in records.values() {
                let hit = rec.id.to_lowercase().contains(&pat)
                    || rec.fields.iter().any(|(k, v)| {
                        k.to_lowercase().contains(&pat) || v.to_lowercase().contains(&pat)
                    });
                if hit {
                    out.push(format!("{table}/{} {}", rec.id, format_fields(&rec.fields)));
                }
            }
        }
        out
    }

    // ---- tabele / kolekcje ----
    pub fn table_insert(
        &mut self,
        ns: &str,
        table: &str,
        id: &str,
        fields: BTreeMap<String, String>,
    ) -> Result<bool> {
        check_name("tabela", table)?;
        check_key(id)?;
        for (k, v) in &fields {
            check_key(k)?;
            check_value(v)?;
        }
        let existed = self
            .ns_mut(ns)?
            .tables
            .entry(table.to_string())
            .or_default()
            .insert(
                id.to_string(),
                Record {
                    id: id.to_string(),
                    fields,
                },
            )
            .is_some();
        self.log("table.insert", ns, &format!("{table}/{id}"));
        Ok(existed)
    }
    pub fn table_get(&self, ns: &str, table: &str, id: &str) -> Option<Record> {
        self.ns_ref(ns)?.tables.get(table)?.get(id).cloned()
    }
    pub fn table_delete(&mut self, ns: &str, table: &str, id: &str) -> Result<bool> {
        let existed = self
            .namespaces
            .get_mut(ns)
            .and_then(|n| n.tables.get_mut(table))
            .map(|t| t.remove(id).is_some())
            .unwrap_or(false);
        if existed {
            self.log("table.delete", ns, &format!("{table}/{id}"));
        }
        Ok(existed)
    }
    pub fn table_list(&self, ns: &str, table: &str) -> Vec<Record> {
        self.ns_ref(ns)
            .and_then(|n| n.tables.get(table))
            .map(|t| t.values().cloned().collect())
            .unwrap_or_default()
    }
    pub fn list_tables(&self, ns: &str) -> Vec<(String, usize)> {
        self.ns_ref(ns)
            .map(|n| {
                n.tables
                    .iter()
                    .map(|(name, recs)| (name.clone(), recs.len()))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn table_search(&self, ns: &str, table: &str, pattern: &str) -> Vec<Record> {
        let pat = pattern.to_lowercase();
        self.table_list(ns, table)
            .into_iter()
            .filter(|rec| {
                rec.id.to_lowercase().contains(&pat)
                    || rec.fields.iter().any(|(k, v)| {
                        k.to_lowercase().contains(&pat) || v.to_lowercase().contains(&pat)
                    })
            })
            .collect()
    }

    // ---- config (globalny albo przestrzeni) ----
    pub fn config_set(&mut self, ns: Option<&str>, key: &str, value: &str) -> Result<()> {
        check_key(key)?;
        check_value(value)?;
        match ns {
            Some(ns) => {
                self.ns_mut(ns)?
                    .config
                    .insert(key.to_string(), value.to_string());
                self.log("config.set", ns, key);
            }
            None => {
                self.config.insert(key.to_string(), value.to_string());
                self.log("config.set", "", key);
            }
        }
        Ok(())
    }
    pub fn config_get(&self, ns: Option<&str>, key: &str) -> Option<String> {
        match ns {
            Some(ns) => self.ns_ref(ns)?.config.get(key).cloned(),
            None => self.config.get(key).cloned(),
        }
    }
    pub fn config_delete(&mut self, ns: Option<&str>, key: &str) -> Result<bool> {
        let existed = match ns {
            Some(ns) => self
                .namespaces
                .get_mut(ns)
                .map(|n| n.config.remove(key).is_some())
                .unwrap_or(false),
            None => self.config.remove(key).is_some(),
        };
        if existed {
            self.log("config.delete", ns.unwrap_or(""), key);
        }
        Ok(existed)
    }
    pub fn config_list(&self, ns: Option<&str>) -> Vec<(String, String)> {
        let map = match ns {
            Some(ns) => self.ns_ref(ns).map(|n| &n.config),
            None => Some(&self.config),
        };
        map.map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    // ---- rejestr usług ----
    pub fn service_register(
        &mut self,
        name: &str,
        address: &str,
        description: &str,
    ) -> Result<bool> {
        check_name("usługa", name)?;
        check_value(address)?;
        check_value(description)?;
        if address.is_empty() {
            return Err("usługa wymaga adresu".into());
        }
        let existed = self
            .services
            .insert(
                name.to_string(),
                Service {
                    name: name.to_string(),
                    address: address.to_string(),
                    description: description.to_string(),
                    updated: now_secs(),
                },
            )
            .is_some();
        self.log("service.register", "", name);
        Ok(existed)
    }
    pub fn service_get(&self, name: &str) -> Option<Service> {
        self.services.get(name).cloned()
    }
    pub fn service_remove(&mut self, name: &str) -> Result<bool> {
        let existed = self.services.remove(name).is_some();
        if existed {
            self.log("service.remove", "", name);
        }
        Ok(existed)
    }
    pub fn service_list(&self) -> Vec<Service> {
        self.services.values().cloned().collect()
    }

    pub fn history_tail(&self, limit: usize) -> Vec<HistoryEntry> {
        let start = self.history.len().saturating_sub(limit);
        self.history[start..].to_vec()
    }

    pub fn stats(&self) -> Value {
        let keys: usize = self.namespaces.values().map(|n| n.kv.len()).sum();
        let records: usize = self
            .namespaces
            .values()
            .flat_map(|n| n.tables.values())
            .map(|t| t.len())
            .sum();
        let tables: usize = self.namespaces.values().map(|n| n.tables.len()).sum();
        Value::obj(vec![
            ("namespaces", Value::Num(self.namespaces.len() as i64)),
            ("keys", Value::Num(keys as i64)),
            ("tables", Value::Num(tables as i64)),
            ("records", Value::Num(records as i64)),
            ("services", Value::Num(self.services.len() as i64)),
            ("config_keys", Value::Num(self.config.len() as i64)),
            ("history", Value::Num(self.history.len() as i64)),
        ])
    }

    // ---- serializacja (format własny = koperta JSON) ----
    pub fn to_value(&self) -> Value {
        let namespaces = self
            .namespaces
            .iter()
            .map(|(name, ns)| {
                let tables = ns
                    .tables
                    .iter()
                    .map(|(t, recs)| {
                        (
                            t.clone(),
                            Value::Arr(
                                recs.values()
                                    .map(|r| {
                                        Value::obj(vec![
                                            ("id", Value::Str(r.id.clone())),
                                            ("fields", str_map_value(&r.fields)),
                                        ])
                                    })
                                    .collect(),
                            ),
                        )
                    })
                    .collect();
                (
                    name.clone(),
                    Value::obj(vec![
                        ("kv", str_map_value(&ns.kv)),
                        ("tables", Value::Obj(tables)),
                        ("config", str_map_value(&ns.config)),
                    ]),
                )
            })
            .collect();
        let services = self
            .services
            .values()
            .map(|s| {
                Value::obj(vec![
                    ("name", Value::Str(s.name.clone())),
                    ("address", Value::Str(s.address.clone())),
                    ("description", Value::Str(s.description.clone())),
                    ("updated", Value::Num(s.updated)),
                ])
            })
            .collect();
        let history = self
            .history
            .iter()
            .map(|h| {
                Value::obj(vec![
                    ("ts", Value::Num(h.ts)),
                    ("op", Value::Str(h.op.clone())),
                    ("namespace", Value::Str(h.namespace.clone())),
                    ("detail", Value::Str(h.detail.clone())),
                ])
            })
            .collect();
        Value::obj(vec![
            ("format", Value::Str(FORMAT.into())),
            ("version", Value::Num(FORMAT_VERSION)),
            ("namespaces", Value::Obj(namespaces)),
            ("config", str_map_value(&self.config)),
            ("services", Value::Arr(services)),
            ("history", Value::Arr(history)),
        ])
    }

    pub fn from_value(v: &Value) -> Result<Db> {
        if let Some(f) = v.get("format") {
            if f.as_str() != Some(FORMAT) {
                return Err(format!("obcy format pliku: {:?}", f.as_str()));
            }
        }
        if let Some(ver) = v.get("version").and_then(Value::as_i64) {
            if ver > FORMAT_VERSION {
                return Err(format!(
                    "wersja formatu {ver} nowsza niż obsługiwana {FORMAT_VERSION}"
                ));
            }
        }
        let mut db = Db::default();
        db.namespaces.clear();
        if let Some(namespaces) = v.get("namespaces").and_then(Value::as_obj) {
            for (name, nv) in namespaces {
                check_name("przestrzeń", name)?;
                let mut ns = Namespace {
                    kv: value_str_map(nv.get("kv"))?,
                    config: value_str_map(nv.get("config"))?,
                    tables: BTreeMap::new(),
                };
                if let Some(tables) = nv.get("tables").and_then(Value::as_obj) {
                    for (tname, tv) in tables {
                        check_name("tabela", tname)?;
                        let mut records = BTreeMap::new();
                        for rv in tv.as_arr().cloned().unwrap_or_default() {
                            let id = rv
                                .get("id")
                                .and_then(Value::as_str)
                                .ok_or("rekord bez id")?
                                .to_string();
                            check_key(&id)?;
                            records.insert(
                                id.clone(),
                                Record {
                                    id,
                                    fields: value_str_map(rv.get("fields"))?,
                                },
                            );
                        }
                        ns.tables.insert(tname.clone(), records);
                    }
                }
                db.namespaces.insert(name.clone(), ns);
            }
        }
        if db.namespaces.is_empty() {
            db.namespaces
                .insert(DEFAULT_NS.to_string(), Namespace::default());
        }
        db.config = value_str_map(v.get("config"))?;
        if let Some(services) = v.get("services").and_then(Value::as_arr) {
            for sv in services {
                let name = sv
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or("usługa bez nazwy")?
                    .to_string();
                check_name("usługa", &name)?;
                db.services.insert(
                    name.clone(),
                    Service {
                        name,
                        address: sv
                            .get("address")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        description: sv
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        updated: sv.get("updated").and_then(Value::as_i64).unwrap_or(0),
                    },
                );
            }
        }
        if let Some(history) = v.get("history").and_then(Value::as_arr) {
            for hv in history
                .iter()
                .rev()
                .take(HISTORY_CAP)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                db.history.push(HistoryEntry {
                    ts: hv.get("ts").and_then(Value::as_i64).unwrap_or(0),
                    op: hv.get("op").and_then(Value::as_str).unwrap_or("").into(),
                    namespace: hv
                        .get("namespace")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    detail: hv
                        .get("detail")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                });
            }
        }
        Ok(db)
    }

    pub fn to_json(&self) -> String {
        self.to_value().to_json_pretty()
    }
    pub fn from_json(text: &str) -> Result<Db> {
        Db::from_value(&json::parse(text)?)
    }

    /// Import: `replace` podmienia całość, inaczej scala (import wygrywa
    /// przy konflikcie klucza/rekordu/usługi; historia importu dokładana).
    pub fn import(&mut self, other: Db, replace: bool) {
        if replace {
            let mut other = other;
            other.log("import.replace", "", "");
            *self = other;
            return;
        }
        for (name, ons) in other.namespaces {
            let ns = self.namespaces.entry(name).or_default();
            ns.kv.extend(ons.kv);
            ns.config.extend(ons.config);
            for (t, recs) in ons.tables {
                ns.tables.entry(t).or_default().extend(recs);
            }
        }
        self.config.extend(other.config);
        self.services.extend(other.services);
        self.log("import.merge", "", "");
    }
}

pub fn format_fields(fields: &BTreeMap<String, String>) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn str_map_value(map: &BTreeMap<String, String>) -> Value {
    Value::Obj(
        map.iter()
            .map(|(k, v)| (k.clone(), Value::Str(v.clone())))
            .collect(),
    )
}

fn value_str_map(v: Option<&Value>) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    if let Some(obj) = v.and_then(Value::as_obj) {
        for (k, val) in obj {
            check_key(k)?;
            let s = val
                .as_str()
                .ok_or_else(|| format!("wartość klucza {k} nie jest napisem"))?;
            check_value(s)?;
            out.insert(k.clone(), s.to_string());
        }
    }
    Ok(out)
}

/// Domyślna ścieżka: `$ZLOM_DB_PATH`, inaczej `~/.zlom-db/db.rdza`.
pub fn default_path() -> PathBuf {
    if let Ok(p) = std::env::var("ZLOM_DB_PATH") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() => PathBuf::from(home).join(".zlom-db").join("db.rdza"),
        _ => PathBuf::from(".zlom-db").join("db.rdza"),
    }
}

/// Blokada pliku (create_new); przeterminowana (>30 s) jest przejmowana,
/// żeby zawieszony proces nie blokował bazy na zawsze.
pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    pub fn acquire(db_path: &Path, timeout: Duration) -> Result<FileLock> {
        let lock_path = lock_path_for(db_path);
        if let Some(parent) = lock_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                set_dir_private(parent);
            }
        }
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&lock_path) {
                Ok(mut f) => {
                    let _ = writeln!(f, "{}", std::process::id());
                    return Ok(FileLock { path: lock_path });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&lock_path)
                        .and_then(|m| m.modified())
                        .map(|t| {
                            t.elapsed()
                                .map(|d| d > Duration::from_secs(30))
                                .unwrap_or(false)
                        })
                        .unwrap_or(false);
                    if stale {
                        let _ = fs::remove_file(&lock_path);
                        continue;
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(format!(
                            "baza zablokowana ({}); inny proces pisze?",
                            lock_path.display()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(format!("{}: {e}", lock_path.display())),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn lock_path_for(db_path: &Path) -> PathBuf {
    let mut name = db_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "db.rdza".into());
    name.push_str(".lock");
    db_path.with_file_name(name)
}

fn set_dir_private(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn set_file_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Zapis atomowy: plik tymczasowy 0600 w tym samym katalogu, fsync,
/// rename na docelowy, fsync katalogu (unix). Czytelnik widzi starą
/// albo nową całość, nigdy połowę.
pub fn atomic_write(path: &Path, contents: &[u8]) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        set_dir_private(parent);
    }
    let dir = parent
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let tmp = dir.join(format!(
        ".zlom-db-tmp-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let write_tmp = || -> Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&tmp)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.write_all(contents)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.sync_all()
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        Ok(())
    };
    if let Err(e) = write_tmp() {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })?;
    set_file_private(path);
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(&dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

pub fn read_capped(path: &Path) -> Result<String> {
    let meta = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: nie jest zwykłym plikiem", path.display()));
    }
    if meta.len() > MAX_FILE {
        return Err(format!("{}: plik za duży (limit 64 MiB)", path.display()));
    }
    let mut text = String::new();
    fs::File::open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .take(MAX_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if text.len() as u64 > MAX_FILE {
        return Err(format!("{}: plik za duży (limit 64 MiB)", path.display()));
    }
    Ok(text)
}

/// Magazyn: ścieżka + blokada + transakcje.
#[derive(Debug, Clone)]
pub struct Store {
    pub path: PathBuf,
    pub lock_timeout: Duration,
}

impl Store {
    pub fn new(path: PathBuf) -> Store {
        Store {
            path,
            lock_timeout: Duration::from_secs(5),
        }
    }

    /// Wczytuje bazę; brak pliku = pusta baza (nie tworzy pliku).
    pub fn load(&self) -> Result<Db> {
        if !self.path.exists() {
            return Ok(Db::default());
        }
        let text = read_capped(&self.path)?;
        if text.trim().is_empty() {
            return Ok(Db::default());
        }
        Db::from_json(&text).map_err(|e| format!("{}: {e}", self.path.display()))
    }

    /// Transakcja: blokada -> wczytanie -> mutacja -> zapis atomowy.
    /// Błąd mutacji = rollback (plik nietknięty), sukces = całość naraz.
    pub fn update<T>(&self, f: impl FnOnce(&mut Db) -> Result<T>) -> Result<T> {
        let _lock = FileLock::acquire(&self.path, self.lock_timeout)?;
        let mut db = self.load()?;
        let out = f(&mut db)?;
        atomic_write(&self.path, db.to_json().as_bytes())?;
        Ok(out)
    }

    /// Kopia zapasowa: eksport JSON do pliku (0600, atomowo).
    /// Bez ścieżki: `<katalog bazy>/backup-<unix>.json`.
    pub fn backup(&self, dest: Option<&Path>) -> Result<PathBuf> {
        let db = self.load()?;
        let dest = match dest {
            Some(p) => p.to_path_buf(),
            None => {
                let dir = self
                    .path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("."));
                dir.join(format!("backup-{}.json", now_secs()))
            }
        };
        atomic_write(&dest, db.to_json().as_bytes())?;
        Ok(dest)
    }
}
