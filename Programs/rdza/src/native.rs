//! COLA native builder: wypiera cargo i TOML w tym środowisku.
//!
//! Manifest `Cola.rdza` albo `Cargo.rdza` z blokiem `package` jest
//! parsowany własnym formatem .rdza, zależności path budowane są
//! rekurencyjnie, a kompilacja idzie bezpośrednio przez rustc
//! (rlib/bin/cdylib, edition, --cfg feature=..., profil debug/release).
//! Cache przyrostowy: fingerprint (hash źródeł + flag) w
//! `target/cola/fingerprints/`; lockfile `cola.lock.rdza`.
//! `Cargo.toml` powstaje tylko przy jawnym `--compat-cargo`.
//!
//! Zależności SWAPSRV przyjmują wymagania semver
//! (`swapsrv:modul@^1.2`, `@~1.2.3`, `@>=1,<2`, `@1.x`, `@*`,
//! `@latest`; pełne `x.y.z` = dokładna wersja jak dotąd) —
//! rozwiązywane z listy wersji `GET /module/<nazwa>`, offline
//! (`--offline`) z cache `target/cola/deps`. Workspace podstawowy:
//! blok `workspace { members = [...] }` (z pakietem głównym albo
//! bez), budowa członków w kolejności zależności, `-p NAZWA`,
//! `--workspace`/`--all`, `--exclude NAZWA`; zależność członka:
//! `workspace:nazwa[@wymaganie]` albo `path:...[@wymaganie]`.
//!
//! Zależności zewnętrzne z crates.io: `crates:nazwa@wymaganie`
//! albo gołe wymaganie semver — resolver, proc-macro i build scripty
//! zgodne z cargo w module `crates`, kilka wersji tego samego
//! crate'a w niezgodnych klasach semver naraz (jak cargo) oraz
//! `dev-dependencies` korzenia budowane tylko dla test/bench.
//! Limity uczciwie: workspace bez wspólnego target/profili/dziedziczenia
//! pól, fmt/clippy przez rustfmt/clippy-driver gdy są w PATH.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dep {
    pub name: String,
    pub spec: String, // path:... | swapsrv:name@ver | rdza:name@ver
    /// optional = true z Cargo.toml: budowana tylko gdy feature
    /// ją włącza (`dep:nazwa` albo feature o nazwie zależności).
    pub optional: bool,
}

#[derive(Debug, Clone)]
pub struct Manifest {
    pub root: PathBuf,
    pub name: String,
    pub version: String,
    pub edition: String,
    pub lib_path: Option<PathBuf>,
    pub lib_crate_type: String,
    pub bins: Vec<(String, PathBuf)>,
    pub deps: Vec<Dep>,
    /// Blok `dev-dependencies`: budowane tylko dla test/bench
    /// korzenia projektu, nigdy dla build/run/check/doc/clippy
    /// ani dla zależności path (jak w cargo).
    pub dev_deps: Vec<Dep>,
    pub features_default: Vec<String>,
    /// Wszystkie feature z bloku `features` (nazwa -> wartości:
    /// inne feature, `dep:nazwa`, `crate/feature` jak w cargo).
    pub features: BTreeMap<String, Vec<String>>,
    /// Przykłady examples/*.rs i examples/*/main.rs (autodiscovery
    /// jak w cargo); budowane przy cola test, uruchamiane przez
    /// cola run --example NAZWA.
    pub examples: Vec<(String, PathBuf)>,
    pub build_script: Option<PathBuf>,
    /// Członkowie workspace z bloku `workspace { members = [...] }`
    /// (ścieżki względne); puste = zwykły projekt.
    pub workspace_members: Vec<String>,
}

/// Kanoniczna, bezwzględna ścieżka katalogu projektu. Root manifestu
/// bywa względny (cola odpalana z katalogu projektu daje "."),
/// a zależności `path:../../Translations` rozwiązywane względem
/// niego muszą trafić do rustc jako ścieżki bezwzględne — inaczej
/// rustc, uruchamiany z cwd zależności, szuka ich względem złego
/// katalogu (`./../../Translations/src/lib.rs` z wnętrza
/// Translations). Wielkość liter zachowana (Programs != programs).
pub fn absolute_root(root: &Path) -> PathBuf {
    if let Ok(canon) = root.canonicalize() {
        return canon;
    }
    let abs = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(root)
    };
    // Leksykalna normalizacja `.`/`..` dla nieistniejących katalogów.
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

pub fn manifest_path(root: &Path) -> Option<PathBuf> {
    ["Cola.rdza", "Cargo.rdza"]
        .iter()
        .map(|n| root.join(n))
        .find(|p| p.is_file())
}

/// Czy katalog buduje COLA native? Manifest .rdza z blokiem
/// package/workspace albo sam Cargo.toml (czytany natywnie,
/// bez delegacji do cargo).
pub fn is_native_project(root: &Path) -> bool {
    manifest_path(root)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| crate::format::parse(&t).ok())
        .is_some_and(|d| d.block("package").is_some() || d.block("workspace").is_some())
        || root.join("Cargo.toml").is_file()
}

/// Czy manifest jest (też) korzeniem workspace?
pub fn is_workspace(root: &Path) -> bool {
    manifest_path(root)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| crate::format::parse(&t).ok())
        .is_some_and(|d| d.block("workspace").is_some())
}

/// Członkowie workspace (bez pakietu głównego), w kolejności z manifestu.
pub fn workspace_member_roots(root: &Path) -> Result<Vec<PathBuf>, String> {
    if manifest_path(root).is_none() && root.join("Cargo.toml").is_file() {
        let m = load_cargo_toml_manifest(root)?;
        return Ok(m
            .workspace_members
            .iter()
            .map(|rel| absolute_root(&root.join(rel)))
            .collect());
    }
    let path = manifest_path(root)
        .ok_or_else(|| format!("cola: brak Cola.rdza/Cargo.rdza w {}", root.display()))?;
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let doc = crate::format::parse(&text).map_err(|e| e.to_string())?;
    let Some(ws) = doc.block("workspace") else {
        return Ok(Vec::new());
    };
    let members = ws.get_string_list("members").unwrap_or_default();
    let exclude = ws.get_string_list("exclude").unwrap_or_default();
    Ok(members
        .iter()
        .filter(|m| !exclude.contains(m))
        .map(|m| absolute_root(&absolute_root(root).join(m)))
        .collect())
}

/// Manifesty członków workspace; błąd wskazuje członka bez manifestu.
pub fn load_workspace(root: &Path) -> Result<Vec<Manifest>, String> {
    workspace_member_roots(root)?
        .iter()
        .map(|r| {
            load_manifest(r).map_err(|e| format!("cola workspace: członek {}: {e}", r.display()))
        })
        .collect()
}

/// Kolejność budowy członków: zależności path/workspace między
/// członkami przed zależnymi (topologicznie, stabilnie).
pub fn workspace_build_order(members: &[Manifest]) -> Result<Vec<usize>, String> {
    let mut order = Vec::new();
    let mut state = vec![0u8; members.len()]; // 0=nowy 1=w trakcie 2=gotowy
    fn visit(
        i: usize,
        members: &[Manifest],
        state: &mut [u8],
        order: &mut Vec<usize>,
    ) -> Result<(), String> {
        match state[i] {
            2 => return Ok(()),
            1 => {
                return Err(format!(
                    "cola workspace: cykl zależności przy {}",
                    members[i].name
                ))
            }
            _ => {}
        }
        state[i] = 1;
        for dep in &members[i].deps {
            let target = dep
                .spec
                .strip_prefix("workspace:")
                .map(|r| r.split('@').next().unwrap_or(r).to_string())
                .or_else(|| {
                    dep.spec.strip_prefix("path:").and_then(|rel| {
                        let rel = rel.split('@').next().unwrap_or(rel);
                        let root = members[i].root.join(rel);
                        let canon = root.canonicalize().unwrap_or(root);
                        members
                            .iter()
                            .position(|m| {
                                m.root.canonicalize().unwrap_or_else(|_| m.root.clone()) == canon
                            })
                            .map(|j| members[j].name.clone())
                    })
                });
            if let Some(name) = target {
                if let Some(j) = members.iter().position(|m| m.name == name) {
                    if j != i {
                        visit(j, members, state, order)?;
                    }
                }
            }
        }
        state[i] = 2;
        order.push(i);
        Ok(())
    }
    for i in 0..members.len() {
        visit(i, members, &mut state, &mut order)?;
    }
    Ok(order)
}

/// Członek workspace o danej nazwie, szukany w górę od `from`
/// (korzeń workspace może być katalogiem nadrzędnym).
fn find_workspace_member(from: &Path, name: &str) -> Result<Manifest, String> {
    let mut dir = Some(from);
    for _ in 0..6 {
        let Some(d) = dir else { break };
        if is_workspace(d) {
            for m in load_workspace(d)? {
                if m.name == name {
                    return Ok(m);
                }
            }
            return Err(format!(
                "cola: workspace {} nie ma członka {name}",
                d.display()
            ));
        }
        dir = d.parent();
    }
    Err(format!(
        "cola: zależność workspace:{name}: brak korzenia workspace nad {}",
        from.display()
    ))
}

/// Cele autodiscovery jak w cargo: `<dir>/*.rs` i
/// `<dir>/*/main.rs`, posortowane po nazwie. Używane dla
/// src/bin, examples, tests i benches.
pub fn discover_targets(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let path = e.path();
            if path.is_file() && path.extension().is_some_and(|x| x == "rs") {
                if let Some(stem) = path.file_stem() {
                    out.push((stem.to_string_lossy().into_owned(), path));
                }
            } else if path.is_dir() {
                let main = path.join("main.rs");
                if main.is_file() {
                    out.push((e.file_name().to_string_lossy().into_owned(), main));
                }
            }
        }
    }
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

impl Manifest {
    /// Rozwiązane feature jak w cargo: default (chyba że
    /// --no-default-features) + --features + --all-features,
    /// z ekspansją wartości feature (inne feature; `dep:nazwa`
    /// i `crate/feature` nie tworzą własnego cfg). Nieznana
    /// feature żądana wprost to błąd, nie ciche ignorowanie.
    pub fn resolved_features(&self, opts: &BuildOptions) -> Result<BTreeSet<String>, String> {
        let mut wanted: Vec<String> = Vec::new();
        if !opts.no_default_features {
            wanted.extend(self.features_default.iter().cloned());
        }
        wanted.extend(opts.features.iter().cloned());
        if opts.all_features {
            wanted.extend(self.features.keys().cloned());
        }
        let mut out: BTreeSet<String> = BTreeSet::new();
        // (nazwa, żądana wprost z CLI): wartości feature bez
        // własnej definicji to cfg (styl .rdza default = ["x"]),
        // nie błąd; literówka w --features to błąd.
        let direct: BTreeSet<String> = opts.features.iter().cloned().collect();
        let mut queue = wanted;
        while let Some(f) = queue.pop() {
            if f.starts_with("dep:") || f.contains('/') {
                continue;
            }
            if direct.contains(&f)
                && !self.features.is_empty()
                && !self.features.contains_key(&f)
                && !self.deps.iter().any(|d| d.name == f)
                && !self.dev_deps.iter().any(|d| d.name == f)
            {
                return Err(format!(
                    "cola: {} nie ma feature {f:?} (są: {})",
                    self.name,
                    self.features.keys().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            if out.insert(f.clone()) {
                if let Some(vals) = self.features.get(&f) {
                    queue.extend(vals.iter().cloned());
                }
            }
        }
        Ok(out)
    }
}

/// Minimalny, ale prawdziwy odczyt Cargo.toml jako manifestu
/// COLA: [package], [lib], [[bin]], [dependencies],
/// [dev-dependencies], [features], [workspace]. Zależności:
/// wersja, path, features, default-features, optional, package
/// (rename). git = jasny błąd przy budowie. Użytkownik COLA
/// pisze .rdza; to ścieżka dla istniejących projektów cargo,
/// żeby cargo nie było potrzebne do build/test/run.
pub fn load_cargo_toml_manifest(root: &Path) -> Result<Manifest, String> {
    let root_buf = absolute_root(root);
    let root = &root_buf;
    let text = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| format!("cola: Cargo.toml: {e}"))?;
    // Sekcje: nazwa -> wpisy (klucz, wartość) z łączeniem linii
    // przy niezamkniętych nawiasach [] {}.
    let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut current;
    let mut pending = String::new();
    for raw in text.lines() {
        // Komentarz # poza stringiem (uproszczenie: pierwszy #).
        let line = match raw.find('#') {
            Some(i) if !raw[..i].contains('"') || raw[..i].matches('"').count() % 2 == 0 => {
                &raw[..i]
            }
            _ => raw,
        };
        let line = line.trim();
        if pending.is_empty() && line.starts_with('[') && line.ends_with(']') {
            current = line.trim_matches(['[', ']']).trim().to_string();
            sections.push((current.clone(), Vec::new()));
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if !pending.is_empty() {
            pending.push(' ');
        }
        pending.push_str(line);
        let depth = pending.chars().fold(0i32, |d, c| match c {
            '[' | '{' => d + 1,
            ']' | '}' => d - 1,
            _ => d,
        });
        if depth > 0 {
            continue;
        }
        let entry = std::mem::take(&mut pending);
        if let Some((k, v)) = entry.split_once('=') {
            if sections.is_empty() {
                sections.push((String::new(), Vec::new()));
            }
            sections
                .last_mut()
                .unwrap()
                .1
                .push((k.trim().trim_matches('"').to_string(), v.trim().to_string()));
        }
    }
    let get = |sec: &str, key: &str| -> Option<String> {
        sections
            .iter()
            .filter(|(n, _)| n == sec)
            .flat_map(|(_, e)| e.iter())
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.trim().trim_matches('"').to_string())
    };
    let str_list = |v: &str| -> Vec<String> {
        v.trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
            .map(|x| x.trim().trim_matches('"').to_string())
            .filter(|x| !x.is_empty())
            .collect()
    };
    let workspace_members = get("workspace", "members")
        .map(|v| str_list(&v))
        .unwrap_or_default();
    let name = get("package", "name").unwrap_or_else(|| {
        root.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "app".into())
    });
    let mut features: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (sec, entries) in &sections {
        if sec == "features" {
            for (k, v) in entries {
                features.insert(k.clone(), str_list(v));
            }
        }
    }
    let features_default = features.get("default").cloned().unwrap_or_default();
    let parse_dep = |key: &str, val: &str| -> Dep {
        let val = val.trim();
        if val.starts_with('"') {
            return Dep {
                name: key.to_string(),
                spec: val.trim_matches('"').to_string(),
                optional: false,
            };
        }
        // Inline table { version = "1", features = [...], ... }
        let field = |f: &str| -> Option<String> {
            let pat = f.to_string();
            val.split(',').find_map(|part| {
                let (k, v) = part.trim().trim_matches(['{', '}']).split_once('=')?;
                (k.trim() == pat).then(|| v.trim().to_string())
            })
        };
        // features = [...] zawiera przecinki: wytnij osobno.
        let dep_features: Vec<String> = val
            .split_once("features")
            .and_then(|(_, rest)| rest.split_once('['))
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(inside, _)| str_list(&format!("[{inside}]")))
            .unwrap_or_default();
        let optional = field("optional").is_some_and(|v| v.trim() == "true");
        let default_features = field("default-features")
            .map(|v| v.trim() != "false")
            .unwrap_or(true);
        if let Some(path) = field("path") {
            let path = path.trim().trim_matches('"');
            let spec = match field("version") {
                Some(v) => format!("path:{path}@{}", v.trim().trim_matches('"')),
                None => format!("path:{path}"),
            };
            return Dep {
                name: key.to_string(),
                spec,
                optional,
            };
        }
        if field("git").is_some() {
            return Dep {
                name: key.to_string(),
                spec: "git:nieobsługiwane".into(),
                optional,
            };
        }
        let real = field("package")
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_else(|| key.to_string());
        let req = field("version")
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_else(|| "*".into());
        let mut feats = dep_features;
        if !default_features {
            feats.push("no-default".into());
        }
        let spec = if feats.is_empty() {
            format!("crates:{real}@{req}")
        } else {
            format!("crates:{real}@{req}+{}", feats.join(","))
        };
        Dep {
            name: key.to_string(),
            spec,
            optional,
        }
    };
    let mut deps = Vec::new();
    let mut dev_deps = Vec::new();
    for (sec, entries) in &sections {
        // [target.'cfg(...)'.dependencies] pomijamy świadomie:
        // zależności per-target to osobny temat, nie cichy błąd
        // dla zwykłych projektów.
        let target = match sec.as_str() {
            "dependencies" => Some(&mut deps),
            "dev-dependencies" => Some(&mut dev_deps),
            _ => None,
        };
        if let Some(out) = target {
            for (k, v) in entries {
                out.push(parse_dep(k, v));
            }
        }
    }
    let lib_path = get("lib", "path").map(|p| root.join(p)).or_else(|| {
        let p = root.join("src/lib.rs");
        p.is_file().then_some(p)
    });
    let lib_crate_type = if get("lib", "proc-macro").is_some_and(|v| v == "true") {
        "proc-macro".to_string()
    } else {
        get("lib", "crate-type")
            .map(|v| {
                str_list(&v)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "rlib".into())
            })
            .unwrap_or_else(|| "rlib".into())
    };
    let mut bins: Vec<(String, PathBuf)> = Vec::new();
    for (sec, entries) in &sections {
        if sec == "[bin]" || sec == "bin" {
            let bn = entries
                .iter()
                .find(|(k, _)| k == "name")
                .map(|(_, v)| v.trim().trim_matches('"').to_string());
            let bp = entries
                .iter()
                .find(|(k, _)| k == "path")
                .map(|(_, v)| v.trim().trim_matches('"').to_string());
            if let (Some(n), Some(p)) = (bn, bp) {
                bins.push((n, root.join(p)));
            }
        }
    }
    if bins.is_empty() {
        let main = root.join("src/main.rs");
        if main.is_file() {
            bins.push((name.clone(), main));
        }
    }
    for (n, path) in discover_targets(&root.join("src/bin")) {
        if !bins.iter().any(|(x, p)| *x == n || *p == path) {
            bins.push((n, path));
        }
    }
    bins.sort();
    Ok(Manifest {
        root: root_buf.clone(),
        name,
        version: get("package", "version").unwrap_or_else(|| "0.1.0".into()),
        edition: get("package", "edition").unwrap_or_else(|| "2015".into()),
        lib_path,
        lib_crate_type,
        bins,
        deps,
        dev_deps,
        features_default,
        features,
        examples: discover_targets(&root.join("examples")),
        build_script: {
            let p = root.join("build.rs");
            p.is_file().then_some(p)
        },
        workspace_members,
    })
}

pub fn load_manifest(root: &Path) -> Result<Manifest, String> {
    let root_buf = absolute_root(root);
    let root = &root_buf;
    // Sam Cargo.toml (albo deskryptor akcji Cola.rdza obok niego):
    // manifest czytany natywnie, cargo niepotrzebne.
    let rdza_is_manifest = manifest_path(root)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| crate::format::parse(&t).ok())
        .is_some_and(|d| d.block("package").is_some() || d.block("workspace").is_some());
    if !rdza_is_manifest && root.join("Cargo.toml").is_file() {
        return load_cargo_toml_manifest(root);
    }
    let path = manifest_path(root).ok_or_else(|| {
        format!(
            "cola: brak Cola.rdza/Cargo.rdza/Cargo.toml w {}",
            root.display()
        )
    })?;
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let doc = crate::format::parse(&text).map_err(|e| e.to_string())?;
    let workspace_members = doc
        .block("workspace")
        .and_then(|b| b.get_string_list("members"))
        .unwrap_or_default();
    let Some(pkg) = doc.block("package") else {
        // Korzeń workspace bez pakietu głównego: manifest syntetyczny,
        // budowani są tylko członkowie (native_command).
        if doc.block("workspace").is_some() {
            return Ok(Manifest {
                root: root_buf.clone(),
                name: root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "workspace".into()),
                version: "0.0.0".into(),
                edition: "2021".into(),
                lib_path: None,
                lib_crate_type: "rlib".into(),
                bins: Vec::new(),
                deps: Vec::new(),
                dev_deps: Vec::new(),
                features_default: Vec::new(),
                features: BTreeMap::new(),
                examples: Vec::new(),
                build_script: None,
                workspace_members,
            });
        }
        return Err(
            "cola: manifest .rdza bez bloku package (to deskryptor akcji, nie manifest)".into(),
        );
    };
    let name = pkg.get_str("name").unwrap_or("app").to_string();
    let lib_block = doc.block("lib");
    let lib_path = lib_block
        .and_then(|b| b.get_str("path"))
        .map(|p| root.join(p))
        .or_else(|| {
            let p = root.join("src/lib.rs");
            p.is_file().then_some(p)
        });
    let lib_crate_type = lib_block
        .and_then(|b| b.get_str("crate_type"))
        .unwrap_or("rlib")
        .to_string();
    let mut bins = Vec::new();
    for b in doc.blocks_named("bin") {
        if let (Some(n), Some(p)) = (b.get_str("name"), b.get_str("path")) {
            bins.push((n.to_string(), root.join(p)));
        }
    }
    if bins.is_empty() {
        let main = root.join("src/main.rs");
        if main.is_file() {
            bins.push((name.clone(), main));
        }
    }
    // Autodiscovery jak w cargo: src/bin/*.rs i src/bin/*/main.rs
    // (Translations: 56 programów język2język obok translate).
    for (n, path) in discover_targets(&root.join("src/bin")) {
        if !bins.iter().any(|(x, p)| *x == n || *p == path) {
            bins.push((n, path));
        }
    }
    bins.sort();
    let examples = discover_targets(&root.join("examples"));
    let parse_deps = |block: Option<&crate::format::Block>| -> Vec<Dep> {
        let mut out = Vec::new();
        if let Some(d) = block {
            for a in &d.assignments {
                if let Some(spec) = a.value.as_str() {
                    out.push(Dep {
                        name: a.key.clone(),
                        spec: spec.to_string(),
                        optional: false,
                    });
                }
            }
        }
        out
    };
    let deps = parse_deps(doc.block("dependencies"));
    let dev_deps = parse_deps(
        doc.block("dev-dependencies")
            .or_else(|| doc.block("dev_dependencies")),
    );
    let features_default = doc
        .block("features")
        .and_then(|b| b.get_string_list("default"))
        .unwrap_or_default();
    let mut features: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(fb) = doc.block("features") {
        for a in &fb.assignments {
            let vals = fb.get_string_list(&a.key).unwrap_or_default();
            features.insert(a.key.clone(), vals);
        }
    }
    let build_script = {
        let p = root.join("build.rs");
        p.is_file().then_some(p)
    };
    Ok(Manifest {
        root: root_buf.clone(),
        name,
        version: pkg.get_str("version").unwrap_or("0.1.0").to_string(),
        edition: pkg.get_str("edition").unwrap_or("2021").to_string(),
        lib_path,
        lib_crate_type,
        bins,
        deps,
        dev_deps,
        features_default,
        features,
        examples,
        build_script,
        workspace_members,
    })
}

#[derive(Debug, Default, Clone)]
pub struct BuildOptions {
    pub release: bool,
    pub features: Vec<String>,
    pub target: Option<String>,
    pub bin: Option<String>,
    pub compat_cargo: bool,
    /// `-p/--package NAZWA`: tylko ten członek workspace.
    pub package: Option<String>,
    /// `--workspace/--all`: wszyscy członkowie (domyślnie też).
    pub workspace: bool,
    pub exclude: Vec<String>,
    /// `--offline`: zależności swapsrv tylko z cache target/cola/deps.
    pub offline: bool,
    /// `cola doc --document-private-items`, `--open`, `--no-deps`.
    pub doc_private: bool,
    pub doc_open: bool,
    pub doc_no_deps: bool,
    /// test/bench: dołóż dev-dependencies korzenia (ustawia
    /// `native_command` na podstawie komendy, nie flaga CLI).
    pub include_dev: bool,
    pub all_features: bool,
    pub no_default_features: bool,
    /// `--example NAZWA` dla cola run/build.
    pub example: Option<String>,
}

pub fn parse_options(args: &[String]) -> BuildOptions {
    let mut o = BuildOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--release" => o.release = true,
            "--compat-cargo" => o.compat_cargo = true,
            "--features" => {
                if let Some(v) = args.get(i + 1) {
                    o.features
                        .extend(v.split(',').map(|s| s.trim().to_string()));
                    i += 1;
                }
            }
            "--target" => {
                o.target = args.get(i + 1).cloned();
                i += 1;
            }
            "--bin" => {
                o.bin = args.get(i + 1).cloned();
                i += 1;
            }
            "-p" | "--package" => {
                o.package = args.get(i + 1).cloned();
                i += 1;
            }
            "--workspace" | "--all" => o.workspace = true,
            "--exclude" => {
                if let Some(v) = args.get(i + 1) {
                    o.exclude.push(v.clone());
                }
                i += 1;
            }
            "--offline" => o.offline = true,
            "--all-features" => o.all_features = true,
            "--no-default-features" => o.no_default_features = true,
            "--example" => {
                o.example = o.example.take().or_else(|| args.get(i + 1).cloned());
                i += 1;
            }
            a if a.starts_with("--example=") => o.example = Some(a[10..].to_string()),
            "--document-private-items" => o.doc_private = true,
            "--open" => o.doc_open = true,
            "--no-deps" => o.doc_no_deps = true,
            a if a.starts_with("--features=") => o
                .features
                .extend(a[11..].split(',').map(|s| s.trim().to_string())),
            a if a.starts_with("--target=") => o.target = Some(a[9..].to_string()),
            a if a.starts_with("--bin=") => o.bin = Some(a[6..].to_string()),
            a if a.starts_with("--package=") => o.package = Some(a[10..].to_string()),
            a if a.starts_with("--exclude=") => o.exclude.push(a[10..].to_string()),
            _ => {}
        }
        i += 1;
    }
    o
}

fn fnv(data: &[u8], mut hash: u64) -> u64 {
    for b in data {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Wersja rustc (raz na proces): zmiana toolchaina unieważnia
/// cache, inaczej stary .rlib daje E0786 invalid metadata.
pub(crate) fn rustc_version() -> String {
    use std::sync::OnceLock;
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| {
        Command::new(rustc())
            .args(["--version", "--verbose"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_else(|_| "rustc-nieznany".into())
    })
    .clone()
}

fn fingerprint(manifest: &Manifest, opts: &BuildOptions, extra: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut files = Vec::new();
    if let Some(p) = &manifest.lib_path {
        files.push(p.clone());
    }
    files.extend(manifest.bins.iter().map(|(_, p)| p.clone()));
    // Wszystkie .rs pod src/ wpływają na fingerprint.
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
    }
    walk(&manifest.root.join("src"), &mut files);
    // Manifest i build.rs też wpływają na artefakt.
    if let Some(mp) = manifest_path(&manifest.root) {
        files.push(mp);
    }
    if let Some(bs) = &manifest.build_script {
        files.push(bs.clone());
    }
    files.sort();
    files.dedup();
    for f in files {
        h = fnv(f.to_string_lossy().as_bytes(), h);
        if let Ok(data) = fs::read(&f) {
            h = fnv(&data, h);
        }
    }
    // Selekcja celu (--bin/--example/-p) i include_dev nie
    // zmieniają artefaktu lib/bin: bez normalizacji cola run
    // po cola build kompilowała wszystko od zera.
    let mut norm = opts.clone();
    norm.bin = None;
    norm.example = None;
    norm.package = None;
    norm.exclude.clear();
    norm.workspace = false;
    norm.include_dev = false;
    norm.doc_private = false;
    norm.doc_open = false;
    norm.doc_no_deps = false;
    h = fnv(format!("{norm:?}{extra}").as_bytes(), h);
    h = fnv(rustc_version().as_bytes(), h);
    if let Ok(feats) = manifest.resolved_features(opts) {
        h = fnv(format!("{feats:?}").as_bytes(), h);
    }
    h
}

/// Stamp artefaktu zależności (rozmiar+mtime): przebudowana
/// zależność unieważnia fingerprint konsumenta.
fn artifact_stamp(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(m) => {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            format!("{}:{}:{mtime}", path.display(), m.len())
        }
        Err(_) => format!("{}:brak", path.display()),
    }
}

/// Narzędzie toolchaina: COLA_RUSTC dla rustc, inaczej
/// rust-toolchain.toml w górę od cwd (jak rustup, ale bez cargo
/// i bez shima rustup): kanał stable -> ~/.rustup/toolchains/
/// stable-*/bin/<narzędzie>, gdy istnieje. Inaczej z PATH.
pub fn toolchain_tool(name: &str) -> PathBuf {
    if name == "rustc" {
        if let Some(v) = std::env::var_os("COLA_RUSTC") {
            return PathBuf::from(v);
        }
    }
    let mut dir = std::env::current_dir().ok();
    while let Some(d) = dir {
        let tc = d.join("rust-toolchain.toml");
        if let Ok(text) = fs::read_to_string(&tc) {
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("channel") {
                    if let Some(ch) = rest
                        .split('=')
                        .nth(1)
                        .map(|v| v.trim().trim_matches('"').to_string())
                    {
                        if let Some(home) = crate::home_dir() {
                            let base = home.join(".rustup/toolchains");
                            if let Ok(rd) = fs::read_dir(&base) {
                                let mut cands: Vec<PathBuf> = rd
                                    .flatten()
                                    .map(|e| e.path())
                                    .filter(|p| {
                                        p.file_name()
                                            .map(|n| {
                                                n.to_string_lossy().starts_with(&format!("{ch}-"))
                                            })
                                            .unwrap_or(false)
                                    })
                                    .collect();
                                cands.sort();
                                for c in cands {
                                    let tool = c.join("bin").join(name);
                                    if tool.is_file() {
                                        return tool;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            break;
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    PathBuf::from(name)
}

fn rustc() -> PathBuf {
    toolchain_tool("rustc")
}

fn run_cmd(program: &Path, args: &[String], cwd: &Path) -> Result<i32, String> {
    run_cmd_env(program, args, cwd, &[])
}

/// Jak cargo: env!("CARGO_PKG_VERSION") i env!("CARGO_MANIFEST_DIR")
/// w kodzie kompilowanego crate'a muszą działać też natywnie.
fn manifest_env(manifest: &Manifest) -> Vec<(String, String)> {
    let (maj, min, pat) = {
        let mut it = manifest.version.split(['.', '-']);
        (
            it.next().unwrap_or("0").to_string(),
            it.next().unwrap_or("0").to_string(),
            it.next().unwrap_or("0").to_string(),
        )
    };
    vec![
        (
            "CARGO".into(),
            std::env::current_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "cola".into()),
        ),
        ("CARGO_PKG_NAME".into(), manifest.name.clone()),
        ("CARGO_PKG_VERSION".into(), manifest.version.clone()),
        ("CARGO_PKG_VERSION_MAJOR".into(), maj),
        ("CARGO_PKG_VERSION_MINOR".into(), min),
        ("CARGO_PKG_VERSION_PATCH".into(), pat),
        (
            "CARGO_PKG_VERSION_PRE".into(),
            manifest
                .version
                .split_once('-')
                .map(|(_, pre)| pre.to_string())
                .unwrap_or_default(),
        ),
        (
            "CARGO_MANIFEST_DIR".into(),
            manifest.root.to_string_lossy().into_owned(),
        ),
        (
            "CARGO_MANIFEST_PATH".into(),
            manifest_path(&manifest.root)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
    ]
}

/// Zapis przez tmp+rename w tym samym katalogu: symlink celu
/// (np. cola.lock.rdza -> ~/.bashrc w spreparowanym repo) jest
/// zastępowany, nie podążany.
pub fn write_atomic_path(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("tmp-{}-{nonce}", std::process::id()));
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut file = options.open(&tmp).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

fn run_cmd_env(
    program: &Path,
    args: &[String],
    cwd: &Path,
    env: &[(String, String)],
) -> Result<i32, String> {
    // Natywny builder honoruje ten sam sandbox co delegacja cargo:
    // wcześniej --sandbox=full był po cichu ignorowany, a rustc
    // (ładujący proc-macro zależności) i build.rs działały bez
    // limitów, z pełnym środowiskiem. Domyślnie limits.
    eprintln!(
        "[cola:native] {} {}",
        program.display(),
        crate::sandbox::redact_args(args).join(" ")
    );
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec = crate::sandbox::SandboxSpec::new(mode, cwd, Some(Duration::from_secs(3600)));
    let status = crate::sandbox::run(
        &spec,
        program,
        args,
        cwd,
        env,
        &format!("cola {}", program.display()),
    )?;
    Ok(status.code().unwrap_or(1))
}

/// Wynik build scripta zgodnego z cargo.
#[derive(Debug, Default, Clone)]
pub struct BuildScriptOutput {
    pub rustc_args: Vec<String>,
    pub link_args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub rerun_if_changed: Vec<String>,
    pub rerun_if_env_changed: Vec<String>,
    pub warnings: Vec<String>,
}

/// Parsowanie dyrektyw `cargo:`/`cargo::` jak w cargo:
/// rustc-cfg, rustc-link-lib, rustc-link-search, rustc-flags,
/// rustc-env, rerun-if-changed, rerun-if-env-changed, warning, error.
/// Czy argument linkowania z build.rs/cache jest bezpieczny:
/// tylko -l/-L i ich wartości, bez flag przejmujących kompilację
/// (-C linker=, -Z, --extern, -o, @plik odpowiedzi).
pub fn valid_link_arg(arg: &str) -> bool {
    if arg == "-l" || arg == "-L" {
        return true;
    }
    if let Some(v) = arg.strip_prefix("-l") {
        return !v.is_empty()
            && v.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b':' | b'=')
            });
    }
    if let Some(v) = arg.strip_prefix("-L") {
        return !v.is_empty() && !v.bytes().any(|b| b < b' ' || b == 0x7f);
    }
    // Wartość po osobnym -l/-L (nazwa biblioteki albo ścieżka).
    !arg.starts_with('-')
        && !arg.is_empty()
        && arg.len() <= 4096
        && !arg.bytes().any(|b| b < b' ' || b == 0x7f)
}

fn valid_cfg_value(val: &str) -> bool {
    // ident albo ident="wartość" bez wstrzyknięcia kolejnych cfg.
    let (key, value) = match val.split_once('=') {
        Some((k, v)) => (k, Some(v)),
        None => (val, None),
    };
    !key.is_empty()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && value.is_none_or(|v| {
            v.len() >= 2
                && v.starts_with('"')
                && v.ends_with('"')
                && !v[1..v.len() - 1].contains(['"', '\\'])
        })
}

pub fn parse_cargo_directives(out: &str) -> Result<BuildScriptOutput, String> {
    if out.len() > 16 * 1024 * 1024 {
        return Err("cola: build.rs output exceeds the 16 MiB limit".into());
    }
    let mut o = BuildScriptOutput::default();
    for line in out.lines() {
        let line = line.trim();
        let Some(rest) = line
            .strip_prefix("cargo::")
            .or_else(|| line.strip_prefix("cargo:"))
        else {
            continue;
        };
        let (key, val) = rest.split_once('=').unwrap_or((rest, ""));
        match key {
            "rustc-cfg" => {
                if !valid_cfg_value(val) {
                    return Err(format!("cola: build.rs: invalid rustc-cfg {val:?}"));
                }
                o.rustc_args.push(format!("--cfg={val}"));
            }
            "rustc-check-cfg" => {}
            "rustc-link-lib" => {
                // np. static:+whole-archive=foo jest legalne w cargo.
                let lib = val.rsplit('=').next().unwrap_or(val);
                if lib.is_empty()
                    || !lib.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+')
                    })
                {
                    return Err(format!("cola: build.rs: invalid rustc-link-lib {val:?}"));
                }
                o.link_args.push("-l".into());
                o.link_args.push(val.to_string());
            }
            "rustc-link-search" => {
                let v = val.split_once('=').map(|(_, p)| p).unwrap_or(val);
                if v.is_empty() || v.bytes().any(|b| b < b' ') {
                    return Err(format!("cola: build.rs: invalid rustc-link-search {val:?}"));
                }
                o.link_args.push("-L".into());
                o.link_args.push(v.to_string());
            }
            "rustc-flags" => {
                // Jak cargo: tylko -l/-L. Inne flagi (-Clinker=,
                // -Z, --extern) przejmowałyby kompilację projektu.
                let flags: Vec<&str> = val.split_whitespace().collect();
                let mut i = 0;
                while i < flags.len() {
                    let flag = flags[i];
                    if flag == "-l" || flag == "-L" {
                        let Some(value) = flags.get(i + 1) else {
                            return Err(format!(
                                "cola: build.rs: rustc-flags {flag} without value"
                            ));
                        };
                        if !valid_link_arg(value) {
                            return Err(format!(
                                "cola: build.rs: invalid rustc-flags value {value:?}"
                            ));
                        }
                        o.link_args.push(flag.to_string());
                        o.link_args.push(value.to_string());
                        i += 2;
                    } else if (flag.starts_with("-l") || flag.starts_with("-L"))
                        && valid_link_arg(flag)
                    {
                        o.link_args.push(flag.to_string());
                        i += 1;
                    } else {
                        return Err(format!(
                            "cola: build.rs: rustc-flags only allows -l/-L, got {flag:?}"
                        ));
                    }
                }
            }
            "rustc-env" => {
                if let Some((k, v)) = val.split_once('=') {
                    // Env trafia do procesu rustc: LD_PRELOAD/PATH/
                    // RUSTC itp. dawały wykonanie kodu poza build.rs.
                    let upper = k.to_ascii_uppercase();
                    if k.is_empty()
                        || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        || crate::sandbox::env_key_dangerous(k)
                        || matches!(
                            upper.as_str(),
                            "PATH"
                                | "HOME"
                                | "RUSTC"
                                | "RUSTFLAGS"
                                | "RUSTDOCFLAGS"
                                | "CARGO"
                                | "CC"
                                | "CXX"
                                | "AR"
                                | "RANLIB"
                                | "SHELL"
                                | "OUT_DIR"
                                | "CARGO_MANIFEST_DIR"
                                | "CARGO_PKG_NAME"
                                | "CARGO_PKG_VERSION"
                        )
                        || upper.starts_with("CARGO_FEATURE_")
                        || upper.starts_with("CARGO_CFG_")
                    {
                        return Err(format!("cola: build.rs: forbidden rustc-env key {k:?}"));
                    }
                    o.env.push((k.to_string(), v.to_string()));
                }
            }
            "rerun-if-changed" => o.rerun_if_changed.push(val.to_string()),
            "rerun-if-env-changed" => o.rerun_if_env_changed.push(val.to_string()),
            "warning" => o.warnings.push(val.to_string()),
            "error" => return Err(format!("cola: build.rs: {val}")),
            _ => {}
        }
    }
    Ok(o)
}

/// Build script zgodny z cargo: kompilowany rustc (z --extern
/// zależności), uruchamiany z env jak w cargo (CARGO, CARGO_PKG_*,
/// CARGO_MANIFEST_DIR, OUT_DIR, TARGET, HOST, PROFILE, DEBUG,
/// OPT_LEVEL, CARGO_FEATURE_*, RUSTC), timeout 60 s.
#[allow(clippy::too_many_arguments)]
pub fn run_build_script(
    script: &Path,
    root: &Path,
    pkg_name: &str,
    pkg_version: &str,
    edition: &str,
    out_dir: &Path,
    release: bool,
    target: Option<&str>,
    features: &BTreeSet<String>,
    externs: &BTreeMap<String, PathBuf>,
    links: Option<&str>,
) -> Result<BuildScriptOutput, String> {
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let exe = out_dir.join("build-script");
    let mut args = vec![
        "--edition".to_string(),
        edition.to_string(),
        "--cap-lints".into(),
        "allow".into(),
    ];
    // Jak cargo: build.rs widzi cfg(feature=...) włączonych
    // features (np. mime_guess generuje mapy tylko z rev-mappings).
    for f in features {
        args.push("--cfg".into());
        args.push(format!("feature=\"{f}\""));
    }
    for (name, path) in externs {
        args.push("--extern".into());
        args.push(format!("{name}={}", path.display()));
        if let Some(dir) = path.parent() {
            args.push("-L".into());
            args.push(format!("dependency={}", dir.display()));
        }
    }
    args.push(script.to_string_lossy().into_owned());
    args.push("-o".into());
    args.push(exe.to_string_lossy().into_owned());
    if run_cmd(&rustc(), &args, root)? != 0 {
        return Err(format!(
            "cola: build.rs {} nie kompiluje się",
            script.display()
        ));
    }
    let host = crate::crates::host_triple();
    let (major, minor, patch) = {
        let mut it = pkg_version.split('.');
        (
            it.next().unwrap_or("0").to_string(),
            it.next().unwrap_or("0").to_string(),
            it.next()
                .unwrap_or("0")
                .split('-')
                .next()
                .unwrap_or("0")
                .to_string(),
        )
    };
    let mut env: Vec<(String, String)> = vec![
        ("PATH".into(), std::env::var("PATH").unwrap_or_default()),
        (
            "HOME".into(),
            crate::home_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
        (
            "CARGO".into(),
            std::env::current_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "cola".into()),
        ),
        ("CARGO_PKG_NAME".into(), pkg_name.to_string()),
        ("CARGO_PKG_VERSION".into(), pkg_version.to_string()),
        ("CARGO_PKG_VERSION_MAJOR".into(), major),
        ("CARGO_PKG_VERSION_MINOR".into(), minor),
        ("CARGO_PKG_VERSION_PATCH".into(), patch),
        (
            "CARGO_PKG_VERSION_PRE".into(),
            pkg_version
                .split_once('-')
                .map(|(_, pre)| pre.to_string())
                .unwrap_or_default(),
        ),
        (
            "CARGO_MANIFEST_DIR".into(),
            root.to_string_lossy().into_owned(),
        ),
        (
            "CARGO_MANIFEST_LINKS".into(),
            links.unwrap_or("").to_string(),
        ),
        ("OUT_DIR".into(), out_dir.to_string_lossy().into_owned()),
        ("TARGET".into(), target.unwrap_or(&host).to_string()),
        ("HOST".into(), host.clone()),
        (
            "PROFILE".into(),
            if release { "release" } else { "debug" }.into(),
        ),
        (
            "DEBUG".into(),
            if release { "false" } else { "true" }.into(),
        ),
        ("OPT_LEVEL".into(), if release { "3" } else { "0" }.into()),
        ("RUSTC".into(), rustc().to_string_lossy().into_owned()),
        ("CARGO_ENCODED_RUSTFLAGS".into(), String::new()),
    ];
    for f in features {
        env.push((
            format!("CARGO_FEATURE_{}", f.to_ascii_uppercase().replace('-', "_")),
            "1".into(),
        ));
    }
    let triple = target.unwrap_or(&host);
    let parts: Vec<&str> = triple.split('-').collect();
    let arch = parts.first().copied().unwrap_or("");
    let os = parts.get(2).copied().unwrap_or("");
    let env_name = parts.get(3).copied().unwrap_or("");
    let pointer_width = if arch.contains("64") || arch == "aarch64" {
        "64"
    } else {
        "32"
    };
    env.extend([
        ("CARGO_CFG_TARGET_ARCH".into(), arch.to_string()),
        ("CARGO_CFG_TARGET_OS".into(), os.to_string()),
        ("CARGO_CFG_TARGET_ENV".into(), env_name.to_string()),
        (
            "CARGO_CFG_TARGET_POINTER_WIDTH".into(),
            pointer_width.into(),
        ),
        ("CARGO_CFG_TARGET_ENDIAN".into(), "little".into()),
        (
            "CARGO_CFG_TARGET_FAMILY".into(),
            if os == "windows" { "windows" } else { "unix" }.into(),
        ),
    ]);
    // Build script zależności to obcy kod: ten sam sandbox co
    // maintainer scripts (domyślnie limits: timeout 60 s z zabiciem
    // grupy procesów, rlimity, allowlista env; full = namespace,
    // zapis tylko do katalogu roboczego). Wcześniej działał wprost,
    // a stdout/stderr nie były drenowane (deadlock na pełnym pipe).
    let mode = crate::sandbox::resolve_mode(None)?;
    let workdir = if out_dir.starts_with(root) {
        root.to_path_buf()
    } else {
        out_dir.to_path_buf()
    };
    let spec = crate::sandbox::SandboxSpec::new(mode, &workdir, Some(Duration::from_secs(60)));
    let output = crate::sandbox::run_output(
        &spec,
        &exe,
        &[],
        root,
        &env,
        "cola build.rs",
        16 * 1024 * 1024,
    )?;
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("cola: build.rs zakończył się błędem: {out} {err}"));
    }
    let parsed = parse_cargo_directives(&out)?;
    for w in &parsed.warnings {
        eprintln!("[cola:build.rs] warning: {w}");
    }
    Ok(parsed)
}

// --- semver (std-only; COLA native nie zależy od crate semver) ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: String,
}

impl SemVer {
    pub fn parse(s: &str) -> Option<SemVer> {
        let s = s.trim().strip_prefix('v').unwrap_or(s.trim());
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, p.split('+').next().unwrap_or("").to_string()),
            None => (s.split('+').next().unwrap_or(s), String::new()),
        };
        let mut it = core.split('.');
        let major: u64 = it.next()?.parse().ok()?;
        let minor: u64 = it.next().unwrap_or("0").parse().ok()?;
        let patch: u64 = it.next().unwrap_or("0").parse().ok()?;
        if it.next().is_some() {
            return None;
        }
        Some(SemVer {
            major,
            minor,
            patch,
            pre,
        })
    }
    fn cmp_key(&self, other: &SemVer) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Equal => match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Equal,
                (true, false) => Greater, // release > prerelease
                (false, true) => Less,
                (false, false) => {
                    let (a, b): (Vec<&str>, Vec<&str>) = (
                        self.pre.split('.').collect(),
                        other.pre.split('.').collect(),
                    );
                    for i in 0..a.len().max(b.len()) {
                        match (a.get(i), b.get(i)) {
                            (None, Some(_)) => return Less,
                            (Some(_), None) => return Greater,
                            (Some(x), Some(y)) => {
                                let c = match (x.parse::<u64>(), y.parse::<u64>()) {
                                    (Ok(m), Ok(n)) => m.cmp(&n),
                                    (Ok(_), Err(_)) => Less,
                                    (Err(_), Ok(_)) => Greater,
                                    _ => x.cmp(y),
                                };
                                if c != Equal {
                                    return c;
                                }
                            }
                            _ => {}
                        }
                    }
                    Equal
                }
            },
            c => c,
        }
    }
}
impl Ord for SemVer {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.cmp_key(o)
    }
}
impl PartialOrd for SemVer {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Op {
    Exact,
    Caret,
    Tilde,
    Gt,
    Ge,
    Lt,
    Le,
    Wildcard,
}
#[derive(Debug, Clone)]
struct Clause {
    op: Op,
    parts: Vec<Option<u64>>,
    pre: String,
}

/// Wymaganie wersji jak w cargo: `^1.2`, `~1.2.3`, `>=1,<2`, `=1.2.3`,
/// `1.x`, `*`; gołe pełne `x.y.z` = dokładna (zgodność wsteczna
/// specyfikacji swapsrv), gołe `1`/`1.2` = caret jak w cargo.
#[derive(Debug, Clone)]
pub struct VersionReq {
    pub raw: String,
    clauses: Vec<Clause>,
}

impl VersionReq {
    pub fn parse(raw: &str) -> Result<VersionReq, String> {
        let raw = raw.trim();
        if raw.is_empty() || raw == "*" || raw.eq_ignore_ascii_case("latest") {
            return Ok(VersionReq {
                raw: raw.to_string(),
                clauses: Vec::new(),
            });
        }
        let mut clauses = Vec::new();
        for part in raw.split(',') {
            let part = part.trim();
            if part.is_empty() || part == "*" {
                continue;
            }
            let (op, rest) = if let Some(r) = part.strip_prefix(">=") {
                (Op::Ge, r)
            } else if let Some(r) = part.strip_prefix("<=") {
                (Op::Le, r)
            } else if let Some(r) = part.strip_prefix('>') {
                (Op::Gt, r)
            } else if let Some(r) = part.strip_prefix('<') {
                (Op::Lt, r)
            } else if let Some(r) = part.strip_prefix('=') {
                (Op::Exact, r)
            } else if let Some(r) = part.strip_prefix('^') {
                (Op::Caret, r)
            } else if let Some(r) = part.strip_prefix('~') {
                (Op::Tilde, r)
            } else {
                (Op::Wildcard, part)
            }; // rozstrzygane niżej
            let rest = rest.trim().strip_prefix('v').unwrap_or(rest.trim());
            let (core, pre) = match rest.split_once('-') {
                Some((c, p)) => (c, p.split('+').next().unwrap_or("").to_string()),
                None => (rest.split('+').next().unwrap_or(rest), String::new()),
            };
            let mut parts: Vec<Option<u64>> = Vec::new();
            for seg in core.split('.') {
                if matches!(seg, "x" | "X" | "*") {
                    parts.push(None);
                } else {
                    parts.push(Some(
                        seg.parse()
                            .map_err(|_| format!("cola: złe wymaganie wersji {raw:?}"))?,
                    ));
                }
            }
            if parts.is_empty() || parts.len() > 3 || parts[0].is_none() && op != Op::Wildcard {
                return Err(format!("cola: złe wymaganie wersji {raw:?}"));
            }
            let op = if op == Op::Wildcard {
                if parts.iter().any(|p| p.is_none()) {
                    Op::Wildcard
                } else if parts.len() == 3 {
                    Op::Exact
                } else {
                    Op::Caret
                }
            } else {
                op
            };
            clauses.push(Clause { op, parts, pre });
        }
        Ok(VersionReq {
            raw: raw.to_string(),
            clauses,
        })
    }

    pub fn matches(&self, v: &SemVer) -> bool {
        // Prerelease tylko gdy wymaganie samo go wymienia (jak cargo).
        if !v.pre.is_empty()
            && !self.clauses.iter().any(|c| {
                !c.pre.is_empty()
                    && c.parts.first().copied().flatten() == Some(v.major)
                    && c.parts.get(1).copied().flatten().unwrap_or(v.minor) == v.minor
                    && c.parts.get(2).copied().flatten().unwrap_or(v.patch) == v.patch
            })
        {
            return false;
        }
        self.clauses.iter().all(|c| clause_matches(c, v))
    }
}

fn clause_base(c: &Clause) -> SemVer {
    SemVer {
        major: c.parts.first().copied().flatten().unwrap_or(0),
        minor: c.parts.get(1).copied().flatten().unwrap_or(0),
        patch: c.parts.get(2).copied().flatten().unwrap_or(0),
        pre: c.pre.clone(),
    }
}
fn bump(c: &Clause, level: usize) -> SemVer {
    let b = clause_base(c);
    match level {
        0 => SemVer {
            major: b.major + 1,
            minor: 0,
            patch: 0,
            pre: String::new(),
        },
        1 => SemVer {
            major: b.major,
            minor: b.minor + 1,
            patch: 0,
            pre: String::new(),
        },
        _ => SemVer {
            major: b.major,
            minor: b.minor,
            patch: b.patch + 1,
            pre: String::new(),
        },
    }
}
fn clause_matches(c: &Clause, v: &SemVer) -> bool {
    let base = clause_base(c);
    let specified = c.parts.iter().take_while(|p| p.is_some()).count();
    match c.op {
        Op::Exact => {
            if specified == 3 {
                v == &base
            } else {
                v >= &base && v < &bump(c, specified - 1)
            }
        }
        Op::Wildcard => {
            if specified == 0 {
                true
            } else {
                v >= &base && v < &bump(c, specified - 1)
            }
        }
        Op::Caret => {
            if v < &base {
                return false;
            }
            let upper = if base.major > 0 || specified == 1 {
                bump(c, 0)
            } else if base.minor > 0 || specified == 2 {
                bump(c, 1)
            } else {
                bump(c, 2)
            };
            v < &upper
        }
        Op::Tilde => v >= &base && v < &bump(c, if specified >= 2 { 1 } else { 0 }),
        Op::Ge => v >= &base,
        Op::Lt => v < &base,
        Op::Gt => {
            if specified == 3 {
                v > &base
            } else {
                v >= &bump(c, specified - 1)
            }
        }
        Op::Le => {
            if specified == 3 {
                v <= &base
            } else {
                v < &bump(c, specified - 1)
            }
        }
    }
}

/// Najwyższa wersja z listy spełniająca wymaganie (`latest`/`*`:
/// najwyższa stabilna, prerelease tylko gdy nie ma stabilnej).
pub fn resolve_version(req: &str, available: &[String]) -> Result<Option<String>, String> {
    let parsed: Vec<(SemVer, String)> = available
        .iter()
        .filter_map(|s| SemVer::parse(s).map(|v| (v, s.clone())))
        .collect();
    if req.trim().eq_ignore_ascii_case("latest") || req.trim() == "*" || req.trim().is_empty() {
        let stable = parsed.iter().filter(|(v, _)| v.pre.is_empty()).max();
        return Ok(stable
            .or_else(|| parsed.iter().max())
            .map(|(_, s)| s.clone()));
    }
    let req = VersionReq::parse(req)?;
    Ok(parsed
        .iter()
        .filter(|(v, _)| req.matches(v))
        .max()
        .map(|(_, s)| s.clone()))
}

/// Wersje modułu z odpowiedzi `GET /module/<nazwa>` (JSON SWAPSRV).
pub fn parse_swapsrv_versions(json: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = json;
    while let Some(i) = rest.find("\"version\"") {
        rest = &rest[i + 9..];
        let Some(colon) = rest.find(':') else { break };
        rest = rest[colon + 1..].trim_start();
        let Some(stripped) = rest.strip_prefix('"') else {
            continue;
        };
        let Some(end) = stripped.find('"') else { break };
        let v = &stripped[..end];
        if SemVer::parse(v).is_some() && !out.iter().any(|x: &String| x == v) {
            out.push(v.to_string());
        }
        rest = &stripped[end..];
    }
    out
}

fn valid_dep_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 128
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !n.starts_with('.')
        && !n.contains("..")
}

/// Pobranie artefaktu zależności ze SWAPSRV (GET /module/<n>/<v>).
/// query np. "?kind=rlib" dla gotowej biblioteki. Zwraca nagłówki.
type SwapsrvGet = Result<(Vec<(String, String)>, Vec<u8>), String>;

fn swapsrv_get(path: &str) -> SwapsrvGet {
    let base = std::env::var("SWAPSRV_URL").unwrap_or_else(|_| "http://127.0.0.1:7421".into());
    let hostport = base
        .strip_prefix("http://")
        .ok_or("cola: SWAPSRV_URL musi być http://host:port (https przez tor/proxy)")?;
    let hostport = hostport.trim_end_matches('/');
    if hostport.is_empty()
        || hostport.len() > 255
        || hostport.contains('@')
        || !hostport.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':' | b'[' | b']' | b'_')
        })
        || path.bytes().any(|b| b <= b' ' || b == 0x7f)
    {
        return Err(format!(
            "cola: invalid SWAPSRV address/path: {hostport:?} {path:?}"
        ));
    }
    let addr = hostport
        .to_socket_addrs()
        .map_err(|e| format!("cola: SWAPSRV {hostport}: {e}"))?
        .next()
        .ok_or_else(|| format!("cola: SWAPSRV {hostport}: brak adresu"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
        .map_err(|e| format!("cola: SWAPSRV {hostport}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
    let token = std::env::var("SWAPSRV_TOKEN").unwrap_or_default();
    if token.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err("cola: SWAPSRV_TOKEN contains whitespace/control characters".into());
    }
    let auth = if token.is_empty() {
        String::new()
    } else {
        format!("Authorization: Bearer {token}\r\n")
    };
    let req = format!("GET {path} HTTP/1.1\r\nHost: {hostport}\r\n{auth}Connection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    stream
        .take(512 * 1024 * 1024 + 1)
        .read_to_end(&mut resp)
        .map_err(|e| e.to_string())?;
    if resp.len() as u64 > 512 * 1024 * 1024 {
        return Err("cola: SWAPSRV response exceeds the 512 MiB limit".into());
    }
    let split = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("cola: SWAPSRV: zła odpowiedź HTTP")?;
    let head = String::from_utf8_lossy(&resp[..split]).to_string();
    if !head.contains(" 200") {
        return Err(format!(
            "cola: SWAPSRV GET {path}: {}",
            head.lines().next().unwrap_or("")
        ));
    }
    let headers: Vec<(String, String)> = head
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Ok((headers, resp[split + 4..].to_vec()))
}

fn swapsrv_stamp(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.sha256", dest.display()))
}
/// Cache artefaktu SWAPSRV ważny tylko ze zgodnym stemplem SHA-256;
/// podmieniony .rlib w target/cola/deps nie jest używany po cichu.
fn swapsrv_cache_ok(dest: &Path) -> bool {
    let Ok(expected) = fs::read_to_string(swapsrv_stamp(dest)) else {
        return false;
    };
    let expected = expected.trim();
    expected.len() == 64
        && fs::read(dest)
            .map(|data| crate::module_registry::sha256_hex(&data) == expected.to_ascii_lowercase())
            .unwrap_or(false)
}

fn fetch_swapsrv(name: &str, version: &str, dest: &Path) -> Result<(), String> {
    fetch_swapsrv_kind(name, version, dest, None).map(|_| ())
}
fn fetch_swapsrv_kind(
    name: &str,
    version: &str,
    dest: &Path,
    kind: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    if !valid_dep_name(name) || SemVer::parse(version).is_none() {
        return Err(format!(
            "cola: invalid swapsrv name/version {name:?} {version:?}"
        ));
    }
    let q = kind.map(|k| format!("?kind={k}")).unwrap_or_default();
    let (headers, body) = swapsrv_get(&format!("/module/{name}/{version}{q}"))?;
    // x-sha256 z serwera, gdy obecny, musi się zgadzać; stempel
    // zapisujemy zawsze, żeby cache był rewalidowany lokalnie.
    let digest = crate::module_registry::sha256_hex(&body);
    if let Some((_, expected)) = headers.iter().find(|(k, _)| k == "x-sha256") {
        if expected.len() != 64 || digest != expected.to_ascii_lowercase() {
            return Err(format!(
                "cola: SWAPSRV sha256 mismatch for {name} {version}"
            ));
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    write_atomic_path(dest, &body)?;
    write_atomic_path(&swapsrv_stamp(dest), format!("{digest}\n").as_bytes())?;
    Ok(headers)
}

/// Wersje dostępne w SWAPSRV dla modułu (GET /module/<nazwa>).
pub fn fetch_swapsrv_versions(name: &str) -> Result<Vec<String>, String> {
    let (_, body) = swapsrv_get(&format!("/module/{name}"))?;
    let versions = parse_swapsrv_versions(&String::from_utf8_lossy(&body));
    if versions.is_empty() {
        return Err(format!(
            "cola: SWAPSRV nie zna modułu {name} (brak wersji w metadata)"
        ));
    }
    Ok(versions)
}

/// Wersje w lokalnym cache `target/cola/deps/<nazwa>-<wersja>/`.
fn cached_swapsrv_versions(manifest: &Manifest, name: &str) -> Vec<String> {
    let dir = manifest.root.join("target/cola/deps");
    let prefix = format!("{name}-");
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().into_owned();
            if let Some(v) = fname.strip_prefix(&prefix) {
                if SemVer::parse(v).is_some() {
                    out.push(v.to_string());
                }
            }
        }
    }
    out
}

/// Rozwiązuje wymaganie swapsrv na konkretną wersję: online z listy
/// SWAPSRV (fallback: cache z ostrzeżeniem), `--offline` tylko cache.
/// Dokładna wersja x.y.z nie wymaga zapytania o listę.
fn resolve_swapsrv(
    manifest: &Manifest,
    opts: &BuildOptions,
    name: &str,
    req: &str,
) -> Result<String, String> {
    if !valid_dep_name(name) {
        return Err(format!(
            "cola: niedozwolona nazwa zależności swapsrv {name:?}"
        ));
    }
    let exact = SemVer::parse(req).is_some()
        && req
            .trim()
            .trim_start_matches('v')
            .split('-')
            .next()
            .map(|c| c.split('.').count() == 3)
            .unwrap_or(false);
    if exact && !opts.offline {
        return Ok(req.trim().trim_start_matches('v').to_string());
    }
    // cola.lock.rdza: zablokowana wersja swapsrv wygrywa z "latest"
    // i nowszymi wersjami z serwera (reprodukowalność builda).
    if let Ok(text) = fs::read_to_string(manifest.root.join("cola.lock.rdza")) {
        if let Some(versions) = parse_cola_lock_versions(&text).get(name) {
            if let Some(v) = resolve_version(req, versions)? {
                return Ok(v);
            }
        }
    }
    let cached = cached_swapsrv_versions(manifest, name);
    if opts.offline {
        return resolve_version(req, &cached)?.ok_or_else(|| {
            format!(
                "cola: --offline: brak w cache wersji {name} spełniającej {req:?} (jest: {})",
                if cached.is_empty() {
                    "brak".into()
                } else {
                    cached.join(", ")
                }
            )
        });
    }
    match fetch_swapsrv_versions(name) {
        Ok(available) => resolve_version(req, &available)?.ok_or_else(|| {
            format!(
                "cola: SWAPSRV: żadna wersja {name} nie spełnia {req:?} (dostępne: {})",
                available.join(", ")
            )
        }),
        Err(e) => match resolve_version(req, &cached)? {
            Some(v) => {
                eprintln!("[cola:native] SWAPSRV niedostępny ({e}); używam cache {name}@{v}");
                Ok(v)
            }
            None => Err(e),
        },
    }
}

struct Built {
    externs: BTreeMap<String, PathBuf>,
    /// Externy dev-dependencies korzenia; kompilacja test/bench
    /// scala je ponad zwykłych (dev wygrywa przy tej samej nazwie),
    /// lib/bin budowane są bez nich.
    dev_externs: BTreeMap<String, PathBuf>,
    /// Katalogi artefaktów przechodnich (`-L dependency=`).
    /// Przechodnie zależności path NIE wchodzą do externów
    /// korzenia: inaczej np. base64 0.23 zależności path
    /// nadpisałby rootowy base64 0.22 o tej samej nazwie.
    dependency_dirs: Vec<PathBuf>,
    /// Dyrektywy i env własnego build.rs projektu (ustawia
    /// build_project; potrzebne też kompilacji test/bench).
    script_args: Vec<String>,
    script_env: Vec<(String, String)>,
    lock: Vec<(String, String, String)>, // name, version, source
    link_args: Vec<String>,
}

impl Built {
    /// Externy do kompilacji testów/benchy: zwykłe + dev (dev
    /// nadpisuje zwykłą zależność o tej samej lokalnej nazwie,
    /// np. dev base64 0.23 ponad zwykłego 0.22).
    fn test_externs(&self) -> BTreeMap<String, PathBuf> {
        let mut out = self.externs.clone();
        out.extend(self.dev_externs.clone());
        out
    }

    /// `-L dependency=` dla katalogów wszystkich artefaktów
    /// (zwykłych i dev): rustc szuka przechodnich zależności lib
    /// po metadanych, także wersji nadpisanej przez dev-dependency
    /// o tej samej nazwie. Nazwy plików rlib są per wersja, więc
    /// katalogi nie kolidują.
    fn dependency_dir_args(&self) -> Vec<String> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for p in self.externs.values().chain(self.dev_externs.values()) {
            if let Some(d) = p.parent() {
                if !dirs.iter().any(|x| x == d) {
                    dirs.push(d.to_path_buf());
                }
            }
        }
        for d in &self.dependency_dirs {
            if !dirs.contains(d) {
                dirs.push(d.clone());
            }
        }
        dirs.iter()
            .flat_map(|d| ["-L".to_string(), format!("dependency={}", d.display())])
            .collect()
    }
}

fn build_deps(
    manifest: &Manifest,
    opts: &BuildOptions,
    seen: &mut BTreeSet<String>,
    include_dev: bool,
) -> Result<Built, String> {
    let mut built = Built {
        externs: BTreeMap::new(),
        dev_externs: BTreeMap::new(),
        dependency_dirs: Vec::new(),
        script_args: Vec::new(),
        script_env: Vec::new(),
        lock: Vec::new(),
        link_args: Vec::new(),
    };
    // Zwykłe zależności zawsze; dev tylko gdy include_dev (test/bench
    // korzenia). Kolejność: zwykłe najpierw, dev potem.
    let all_deps: Vec<(&Dep, bool)> = manifest
        .deps
        .iter()
        .map(|d| (d, false))
        .chain(
            manifest
                .dev_deps
                .iter()
                .filter(|_| include_dev)
                .map(|d| (d, true)),
        )
        .collect();
    // Optional dependencies: tylko gdy rozwiązane feature je
    // włączają (dep:nazwa w wartościach feature albo feature
    // o nazwie zależności, jak w cargo).
    let resolved_feats = manifest.resolved_features(opts).unwrap_or_default();
    let feat_values: BTreeSet<String> = manifest
        .features
        .iter()
        .filter(|(k, _)| resolved_feats.contains(*k))
        .flat_map(|(_, v)| v.iter().cloned())
        .collect();
    let all_deps: Vec<(&Dep, bool)> = all_deps
        .into_iter()
        .filter(|(dep, _)| {
            !dep.optional
                || resolved_feats.contains(&dep.name)
                || feat_values.contains(&format!("dep:{}", dep.name))
        })
        .collect();
    // Zależności rejestrowe crates.io: spec `crates:nazwa@wymaganie`
    // (features po `+`: crates:serde@^1+derive), `crates:nazwa`
    // (dowolna), albo gołe wymaganie semver (`serde = "^1"`).
    // Rozwiązywane i budowane natywnie, bez cargo/TOML użytkownika.
    let mut registry_deps: Vec<crate::crates::RegistryDep> = Vec::new();
    for (dep, dev) in &all_deps {
        if let Some(rest) = dep.spec.strip_prefix("crates:") {
            let (name_req, feats) = match rest.split_once('+') {
                Some((nr, f)) => (nr, f.split(',').map(|x| x.trim().to_string()).collect()),
                None => (rest, Vec::new()),
            };
            let (name, req) = match name_req.split_once('@') {
                Some((n, r)) if !n.is_empty() => (n.to_string(), r.to_string()),
                Some((_, r)) => (dep.name.clone(), r.to_string()),
                None if name_req.is_empty() => (dep.name.clone(), "*".into()),
                None => (name_req.to_string(), "*".into()),
            };
            // Token `no-default` w features = default-features = false.
            let mut feats: Vec<String> = feats;
            let default_features = !feats.iter().any(|f| f == "no-default");
            feats.retain(|f| f != "no-default");
            registry_deps.push(crate::crates::RegistryDep {
                name,
                local: dep.name.clone(),
                req,
                features: feats,
                default_features,
                dev: *dev,
            });
        } else if dep
            .spec
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || "^~<>=*".contains(c))
            && VersionReq::parse(&dep.spec).is_ok()
        {
            registry_deps.push(crate::crates::RegistryDep {
                name: dep.name.clone(),
                local: dep.name.clone(),
                req: dep.spec.clone(),
                features: Vec::new(),
                default_features: true,
                dev: *dev,
            });
        }
    }
    if !registry_deps.is_empty() {
        let reg = crate::crates::build_registry_deps(
            &registry_deps,
            &manifest.root,
            opts.release,
            opts.offline,
            opts.target.as_deref(),
        )?;
        built.externs.extend(reg.externs);
        built.dev_externs.extend(reg.dev_externs);
        built.dependency_dirs.extend(reg.dependency_dirs);
        built.lock.extend(reg.lock);
        built.link_args.extend(reg.link_args);
    }
    for (dep, dev) in &all_deps {
        if dep.spec.starts_with("crates:")
            || (dep
                .spec
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || "^~<>=*".contains(c))
                && VersionReq::parse(&dep.spec).is_ok())
        {
            continue; // obsłużone przez rejestr wyżej
        }
        if !seen.insert(dep.name.clone()) {
            return Err(format!("cola: cykl zależności przy {}", dep.name));
        }
        // path:<ścieżka>[@wymaganie] | workspace:<nazwa>[@wymaganie]
        let local: Option<(PathBuf, Option<String>)> =
            if let Some(rel) = dep.spec.strip_prefix("path:") {
                let (rel, req) = split_req(rel);
                Some((absolute_root(&manifest.root.join(rel)), req))
            } else if let Some(rest) = dep.spec.strip_prefix("workspace:") {
                let (name, req) = split_req(rest);
                Some((find_workspace_member(&manifest.root, name)?.root, req))
            } else {
                None
            };
        if let Some((dep_root, req)) = local {
            let dep_manifest = load_manifest(&dep_root).map_err(|e| {
                format!(
                    "cola: zależność {} ({}): {e}; rozwiązana ścieżka: {}",
                    dep.name,
                    dep.spec,
                    dep_root.display()
                )
            })?;
            if let Some(req) = &req {
                let v = SemVer::parse(&dep_manifest.version).ok_or_else(|| {
                    format!(
                        "cola: {} ma niesemverową wersję {:?}",
                        dep.name, dep_manifest.version
                    )
                })?;
                if !VersionReq::parse(req)?.matches(&v) {
                    return Err(format!(
                        "cola: zależność {} {} nie spełnia wymagania {req:?} (spec {})",
                        dep.name, dep_manifest.version, dep.spec
                    ));
                }
            }
            let sub = build_project(&dep_manifest, opts, seen, false)?;
            // Przechodnie zależności path: tylko katalogi -L,
            // nie externy korzenia (kolizja nazw/wersji, patrz
            // Built::dependency_dirs).
            built.dependency_dirs.extend(sub.dependency_dirs);
            for p in sub.externs.values() {
                if let Some(d) = p.parent() {
                    built.dependency_dirs.push(d.to_path_buf());
                }
            }
            built.lock.extend(sub.lock);
            dep_manifest
                .lib_path
                .clone()
                .ok_or_else(|| format!("cola: zależność {} bez lib", dep.name))?;
            let rlib = dep_manifest
                .root
                .join("target/cola")
                .join(if opts.release { "release" } else { "debug" })
                .join(format!(
                    "lib{}-{}.rlib",
                    dep_manifest.name.replace('-', "_"),
                    dep_manifest.version
                ));
            if *dev {
                built.dev_externs.insert(dep.name.replace('-', "_"), rlib);
            } else {
                built.externs.insert(dep.name.replace('-', "_"), rlib);
            }
            built.lock.push((
                dep.name.clone(),
                dep_manifest.version.clone(),
                dep.spec.clone(),
            ));
        } else if let Some(rest) = dep.spec.strip_prefix("swapsrv:") {
            // swapsrv:<nazwa>@<wymaganie semver|latest>; bez @ = latest.
            let (n, req) = match rest.split_once('@') {
                Some((n, r)) if !r.is_empty() => (n, r),
                _ => (rest, "latest"),
            };
            let v = resolve_swapsrv(manifest, opts, n, req)?;
            let dir = manifest
                .root
                .join("target/cola/deps")
                .join(format!("{n}-{v}"));
            // Gotowa biblioteka .rlib ze SWAPSRV ma pierwszeństwo:
            // używana wprost jako --extern, bez kompilacji źródła.
            // ABI .rlib zależy od wersji rustc — ostrzegamy przy różnicy.
            let ready_rlib = dir.join(format!("lib{}-{v}.rlib", n.replace('-', "_")));
            if swapsrv_cache_ok(&ready_rlib)
                || (opts.offline && ready_rlib.is_file())
                || (!opts.offline && fetch_swapsrv_kind(n, &v, &ready_rlib, Some("rlib")).is_ok())
            {
                if *dev {
                    built
                        .dev_externs
                        .insert(dep.name.replace('-', "_"), ready_rlib);
                } else {
                    built.externs.insert(dep.name.replace('-', "_"), ready_rlib);
                }
                built
                    .lock
                    .push((dep.name.clone(), v.clone(), dep.spec.clone()));
                seen.remove(&dep.name);
                continue;
            }
            let artifact = dir.join(format!("{n}.rdza"));
            if !swapsrv_cache_ok(&artifact) && !(opts.offline && artifact.is_file()) {
                if opts.offline {
                    return Err(format!("cola: --offline: brak artefaktu {n}@{v} w cache"));
                }
                fetch_swapsrv(n, &v, &artifact)?;
            }
            // Artefakt źródłowy .rs/.rdza kompilowany jako rlib.
            let rlib = dir.join(format!("lib{}-{v}.rlib", n.replace('-', "_")));
            let code = run_cmd(
                &rustc(),
                &[
                    "--edition".into(),
                    manifest.edition.clone(),
                    "--crate-type".into(),
                    "rlib".into(),
                    "--crate-name".into(),
                    n.replace('-', "_"),
                    artifact.to_string_lossy().into_owned(),
                    "-o".into(),
                    rlib.to_string_lossy().into_owned(),
                ],
                &manifest.root,
            )?;
            if code != 0 {
                return Err(format!("cola: zależność swapsrv {n}@{v} nie kompiluje się"));
            }
            if *dev {
                built.dev_externs.insert(dep.name.replace('-', "_"), rlib);
            } else {
                built.externs.insert(dep.name.replace('-', "_"), rlib);
            }
            built
                .lock
                .push((dep.name.clone(), v.clone(), dep.spec.clone()));
        } else if dep.spec.starts_with("rdza:") {
            return Err(format!(
                "cola: zależność {} z repozytorium rdza: najpierw `rdza install {}` albo opublikuj do SWAPSRV (swapsrv:)",
                dep.name, dep.name
            ));
        } else {
            return Err(format!(
                "cola: nieznana specyfikacja zależności {} = {:?} (path:..., workspace:nazwa[@req], swapsrv:nazwa@wymaganie, crates:nazwa@wymaganie[+features], gołe wymaganie semver)",
                dep.name, dep.spec
            ));
        }
        seen.remove(&dep.name);
    }
    Ok(built)
}

/// Dzieli `cel@wymaganie`; `@` liczy się tylko gdy reszta parsuje
/// się jako wymaganie semver (ścieżki z @ zostają w całości).
fn split_req(spec: &str) -> (&str, Option<String>) {
    if let Some((head, tail)) = spec.rsplit_once('@') {
        if !head.is_empty()
            && VersionReq::parse(tail).is_ok()
            && tail
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || "^~<>=*".contains(c))
        {
            return (head, Some(tail.to_string()));
        }
    }
    (spec, None)
}

fn profile_dir(manifest: &Manifest, opts: &BuildOptions) -> PathBuf {
    manifest
        .root
        .join("target/cola")
        .join(if opts.release { "release" } else { "debug" })
}

fn base_args(
    manifest: &Manifest,
    opts: &BuildOptions,
    externs: &BTreeMap<String, PathBuf>,
) -> Vec<String> {
    let mut args = vec![
        "--edition".into(),
        manifest.edition.clone(),
        "-C".into(),
        format!("opt-level={}", if opts.release { 3 } else { 0 }),
        "-C".into(),
        format!("debuginfo={}", if opts.release { 0 } else { 2 }),
    ];
    if let Some(t) = &opts.target {
        args.push("--target".into());
        args.push(t.clone());
    }
    let features: Vec<String> = manifest
        .resolved_features(opts)
        .map(|s| s.into_iter().collect())
        .unwrap_or_else(|_| {
            let mut v = manifest.features_default.clone();
            v.extend(opts.features.clone());
            v
        });
    for f in features {
        args.push("--cfg".into());
        args.push(format!("feature=\"{f}\""));
    }
    for (name, path) in externs {
        args.push("--extern".into());
        args.push(format!("{name}={}", path.display()));
        if let Some(dir) = path.parent() {
            args.push("-L".into());
            args.push(format!("dependency={}", dir.display()));
        }
    }
    args
}

/// Własny build.rs projektu: (argi rustc z dyrektyw, env z
/// cargo:rustc-env). Puste, gdy projekt nie ma build.rs.
type ScriptArgsEnv = (Vec<String>, Vec<(String, String)>);

fn own_build_script(
    manifest: &Manifest,
    opts: &BuildOptions,
    externs: &BTreeMap<String, PathBuf>,
    out: &Path,
) -> Result<ScriptArgsEnv, String> {
    let Some(script) = &manifest.build_script else {
        return Ok((Vec::new(), Vec::new()));
    };
    let feats: BTreeSet<String> = manifest.resolved_features(opts)?;
    let output = run_build_script(
        script,
        &manifest.root,
        &manifest.name,
        &manifest.version,
        &manifest.edition,
        out,
        opts.release,
        opts.target.as_deref(),
        &feats,
        externs,
        None,
    )?;
    let mut args = output.rustc_args;
    args.extend(output.link_args);
    Ok((args, output.env))
}

fn build_project(
    manifest: &Manifest,
    opts: &BuildOptions,
    seen: &mut BTreeSet<String>,
    top: bool,
) -> Result<Built, String> {
    let mut deps = build_deps(manifest, opts, seen, opts.include_dev && top)?;
    let out = profile_dir(manifest, opts);
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let fp_dir = manifest.root.join("target/cola/fingerprints");
    fs::create_dir_all(&fp_dir).map_err(|e| e.to_string())?;
    let stamps: Vec<String> = deps
        .externs
        .values()
        .chain(deps.dev_externs.values())
        .map(|p| artifact_stamp(p))
        .collect();
    let fp = fingerprint(manifest, opts, &stamps.join(";"));
    let fp_file = fp_dir.join(format!(
        "{}-{}",
        manifest.name,
        if opts.release { "release" } else { "debug" }
    ));
    let fresh = fs::read_to_string(&fp_file)
        .map(|s| s.trim() == fp.to_string())
        .unwrap_or(false);
    let lib_out = out.join(format!(
        "lib{}-{}.rlib",
        manifest.name.replace('-', "_"),
        manifest.version
    ));
    let bins_exist = manifest
        .bins
        .iter()
        .filter(|(n, _)| opts.bin.as_deref().map(|b| b == n).unwrap_or(true))
        .all(|(n, _)| out.join(n).is_file());
    // Build script zawsze (też przy świeżym cache): generuje pliki
    // i env potrzebne kompilacji test/bench, nie tylko lib/bin.
    let (cfg_args, script_env) = own_build_script(manifest, opts, &deps.externs, &out)?;
    deps.script_args = cfg_args.clone();
    deps.script_env = script_env.clone();
    if fresh && (manifest.lib_path.is_none() || lib_out.is_file()) && bins_exist {
        eprintln!(
            "[cola:native] {} świeże (cache), pomijam rustc",
            manifest.name
        );
        return Ok(deps);
    }
    let mut args = base_args(manifest, opts, &deps.externs);
    args.extend(deps.dependency_dir_args());
    args.extend(deps.link_args.clone());
    args.extend(cfg_args);
    if let Some(lib) = &manifest.lib_path {
        let mut a = args.clone();
        if manifest.lib_crate_type == "proc-macro" {
            a.push("--extern".into());
            a.push("proc_macro".into());
        }
        if manifest.lib_crate_type == "rlib" {
            let meta = fnv(
                format!(
                    "{}@{}:{}",
                    manifest.name,
                    manifest.version,
                    manifest.root.display()
                )
                .as_bytes(),
                0xcbf29ce484222325,
            );
            a.push("-C".into());
            a.push(format!("metadata={meta:016x}"));
        }
        a.extend([
            "--crate-type".into(),
            manifest.lib_crate_type.clone(),
            "--crate-name".into(),
            manifest.name.replace('-', "_"),
            lib.to_string_lossy().into_owned(),
            "-o".into(),
            lib_out.to_string_lossy().into_owned(),
        ]);
        let mut env = manifest_env(manifest);
        env.extend(script_env.iter().cloned());
        if run_cmd_env(&rustc(), &a, &manifest.root, &env)? != 0 {
            return Err(format!("cola: lib {} nie kompiluje się", manifest.name));
        }
    }
    if top || !manifest.bins.is_empty() {
        // Binarki równolegle (COLA_JOBS, domyślnie rdzenie CPU
        // max 8): Translations ma ich 57, sekwencyjnie to minuty.
        let jobs: Vec<(String, Vec<String>)> = manifest
            .bins
            .iter()
            .filter(|(n, _)| opts.bin.as_deref().map(|b| b == n).unwrap_or(true))
            .map(|(bin_name, bin_path)| {
                let mut a = args.clone();
                if manifest.lib_path.is_some() {
                    a.push("--extern".into());
                    a.push(format!(
                        "{}={}",
                        manifest.name.replace('-', "_"),
                        lib_out.display()
                    ));
                    a.push("-L".into());
                    a.push(format!("dependency={}", out.display()));
                }
                a.extend([
                    "--crate-name".into(),
                    bin_name.replace('-', "_"),
                    bin_path.to_string_lossy().into_owned(),
                    "-o".into(),
                    out.join(bin_name).to_string_lossy().into_owned(),
                ]);
                (bin_name.clone(), a)
            })
            .collect();
        let mut env = manifest_env(manifest);
        env.extend(script_env.iter().cloned());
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
        for chunk in jobs.chunks(parallelism.max(1)) {
            let results: Vec<Result<i32, String>> = std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|(_, a)| {
                        let env = &env;
                        let root = &manifest.root;
                        scope.spawn(move || run_cmd_env(&rustc(), a, root, env))
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join()
                            .unwrap_or_else(|_| Err("cola: wątek rustc padł".into()))
                    })
                    .collect()
            });
            for ((bin_name, _), code) in chunk.iter().zip(results) {
                if code? != 0 {
                    return Err(format!("cola: bin {bin_name} nie kompiluje się"));
                }
            }
        }
    }
    fs::write(&fp_file, fp.to_string()).map_err(|e| e.to_string())?;
    Ok(deps)
}

fn write_lock(manifest: &Manifest, lock: &[(String, String, String)]) -> Result<(), String> {
    let mut text = String::from("# cola.lock.rdza — generowane przez cola native, nie edytuj\n");
    text.push_str(&format!(
        "root {{\n    name = {:?}\n    version = {:?}\n}}\n",
        manifest.name, manifest.version
    ));
    let mut seen_lock = BTreeSet::new();
    for (n, v, s) in lock {
        if !seen_lock.insert((n, v, s)) {
            continue;
        }
        text.push_str(&format!(
            "package {{\n    name = {n:?}\n    version = {v:?}\n    source = {s:?}\n}}\n"
        ));
    }
    write_atomic_path(&manifest.root.join("cola.lock.rdza"), text.as_bytes())
}

/// Wersje z cola.lock.rdza (name -> wersje), do preferencji
/// resolverów crates/swapsrv. Lockfile był wcześniej tylko zapisywany.
pub fn parse_cola_lock_versions(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Ok(doc) = crate::format::parse(text) else {
        return out;
    };
    for block in doc.blocks_named("package") {
        if let (Some(name), Some(version)) = (block.get_str("name"), block.get_str("version")) {
            let list = out.entry(name.to_string()).or_default();
            if !list.iter().any(|v| v == version) {
                list.push(version.to_string());
            }
        }
    }
    out
}

/// Generuje Cargo.toml tylko jako legacy compat (--compat-cargo).
pub fn generate_cargo_toml(manifest: &Manifest) -> String {
    let mut t = format!(
        "# generowane przez cola --compat-cargo; źródłem prawdy jest Cola.rdza\n[package]\nname = {:?}\nversion = {:?}\nedition = {:?}\n",
        manifest.name, manifest.version, manifest.edition
    );
    if !manifest.deps.is_empty() {
        t.push_str("\n[dependencies]\n");
        for d in &manifest.deps {
            if let Some(rel) = d.spec.strip_prefix("path:") {
                t.push_str(&format!("{} = {{ path = {:?} }}\n", d.name, rel));
            }
        }
    }
    if !manifest.dev_deps.is_empty() {
        t.push_str("\n[dev-dependencies]\n");
        for d in &manifest.dev_deps {
            if let Some(rel) = d.spec.strip_prefix("path:") {
                t.push_str(&format!("{} = {{ path = {:?} }}\n", d.name, rel));
            }
        }
    }
    t
}

/// Komenda na workspace: członkowie w kolejności zależności,
/// wspólny indeks dokumentacji i cola.lock.rdza korzenia.
fn workspace_command(
    root: &Path,
    root_manifest: &Manifest,
    cmd: &str,
    args: &[String],
    opts: &BuildOptions,
) -> Result<i32, String> {
    let members = load_workspace(root)?;
    let order = workspace_build_order(&members)?;
    let mut selected: Vec<&Manifest> = order
        .iter()
        .map(|&i| &members[i])
        .filter(|m| !opts.exclude.contains(&m.name))
        .filter(|m| opts.package.as_deref().map(|p| p == m.name).unwrap_or(true))
        .collect();
    if let Some(p) = &opts.package {
        if selected.is_empty() && p != &root_manifest.name {
            return Err(format!(
                "cola workspace: brak członka {p} (są: {})",
                members
                    .iter()
                    .map(|m| m.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let root_is_package = root_manifest.lib_path.is_some() || !root_manifest.bins.is_empty();
    if cmd == "doc" {
        let out = root.join("target/cola/doc");
        let mut entries = Vec::new();
        for m in &selected {
            entries.push(doc_one(m, opts, &out)?);
        }
        if root_is_package && opts.package.is_none() {
            entries.push(doc_one(root_manifest, opts, &out)?);
        }
        fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        fs::write(out.join("index.html"), doc_index_html(&entries)).map_err(|e| e.to_string())?;
        let index = out.join("index.html");
        println!("cola doc (workspace): {}", index.display());
        if opts.doc_open {
            open_in_browser(&index);
        }
        return Ok(0);
    }
    let mut lock: Vec<(String, String, String)> = Vec::new();
    for m in &selected {
        println!("[cola:workspace] {} {} ({})", cmd, m.name, m.root.display());
        // Członek budowany własnym native_command (bez -p/--exclude,
        // żeby nie filtrował samego siebie); reszta flag bez zmian.
        let member_args: Vec<String> = args
            .iter()
            .enumerate()
            .filter(|(i, a)| {
                !(matches!(a.as_str(), "-p" | "--package" | "--exclude")
                    || a.starts_with("--package=")
                    || a.starts_with("--exclude=")
                    || (i > &0 && matches!(args[i - 1].as_str(), "-p" | "--package" | "--exclude")))
            })
            .map(|(_, a)| a.clone())
            .collect();
        let code = native_command(&m.root, cmd, &member_args)?;
        if code != 0 {
            return Ok(code);
        }
        lock.push((
            m.name.clone(),
            m.version.clone(),
            format!(
                "workspace:{}",
                m.root
                    .strip_prefix(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()))
                    .unwrap_or(&m.root)
                    .display()
            ),
        ));
    }
    if root_is_package
        && opts
            .package
            .as_deref()
            .map(|p| p == root_manifest.name)
            .unwrap_or(true)
    {
        // Pakiet główny: buduj bez rekurencji w workspace (członkowie
        // już zbudowani; zależności path/workspace znajdą ich rlib).
        let mut bare = root_manifest.clone();
        bare.workspace_members.clear();
        let code = match cmd {
            "build" | "test" | "bench" => project_build_command(root, &bare, opts, args, cmd)?,
            "clean" => {
                let dir = root.join("target/cola");
                if dir.is_dir() {
                    fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
                }
                0
            }
            _ => {
                // check/test/fmt/clippy pakietu głównego przez tę samą
                // ścieżkę co pojedynczy projekt, na kopii bez workspace
                // nie da się (manifest z dysku) — wykonaj wprost:
                match cmd {
                    "check" => {
                        let deps = build_deps(&bare, opts, &mut BTreeSet::new(), false)?;
                        let out = profile_dir(&bare, opts);
                        fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                        let mut a = base_args(&bare, opts, &deps.externs);
                        a.extend(deps.dependency_dir_args());
                        let src = bare.lib_path.clone()
                            .or_else(|| bare.bins.first().map(|(_, p)| p.clone()))
                            .ok_or("cola check: brak lib/bin")?;
                        if bare.lib_path.as_deref() == Some(src.as_path()) {
                            a.extend(["--crate-type".into(), bare.lib_crate_type.clone()]);
                        }
                        a.extend(["--emit=metadata".into(), "--crate-name".into(),
                            bare.name.replace('-', "_"), src.to_string_lossy().into_owned(),
                            "-o".into(), out.join("check.rmeta").to_string_lossy().into_owned()]);
                        run_cmd(&rustc(), &a, root)?
                    }
                    _ => return Err(format!(
                        "cola workspace: {cmd} pakietu głównego nieobsługiwane; użyj -p {} w jego katalogu albo osobno",
                        bare.name)),
                }
            }
        };
        if code != 0 {
            return Ok(code);
        }
    }
    if cmd == "build" {
        write_lock(root_manifest, &lock)?;
        println!(
            "cola workspace build: {} członków -> cola.lock.rdza",
            selected.len()
        );
    }
    let _ = &mut selected;
    Ok(0)
}

// --- cola doctor: toolchain i projekt ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckLevel {
    Ok,
    Warn,
    Fail,
}
#[derive(Debug, Clone)]
pub struct DoctorCheck {
    pub level: CheckLevel,
    pub label: String,
    pub detail: String,
}

/// Raport doctor: (tekst, kod wyjścia) — kod 1 tylko przy Fail.
pub fn format_doctor(checks: &[DoctorCheck]) -> (String, i32) {
    let mut out = String::from("cola doctor\n");
    let (mut ok, mut warn, mut fail) = (0, 0, 0);
    for c in checks {
        let tag = match c.level {
            CheckLevel::Ok => {
                ok += 1;
                "[ok]  "
            }
            CheckLevel::Warn => {
                warn += 1;
                "[warn]"
            }
            CheckLevel::Fail => {
                fail += 1;
                "[FAIL]"
            }
        };
        out.push_str(&format!("{tag} {}: {}\n", c.label, c.detail));
    }
    out.push_str(&format!("cola doctor: {ok} ok, {warn} warn, {fail} fail\n"));
    (out, if fail > 0 { 1 } else { 0 })
}

fn probe_tool(program: &Path, arg: &str) -> Option<String> {
    let out = Command::new(program).arg(arg).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or("").trim().to_string();
    (!line.is_empty()).then_some(line)
}

fn tool_check(label: &str, program: &Path, required: bool, hint: &str) -> DoctorCheck {
    match probe_tool(program, "--version") {
        Some(v) => DoctorCheck {
            level: CheckLevel::Ok,
            label: label.into(),
            detail: v,
        },
        None => DoctorCheck {
            level: if required {
                CheckLevel::Fail
            } else {
                CheckLevel::Warn
            },
            label: label.into(),
            detail: format!("brak {} w PATH; {hint}", program.display()),
        },
    }
}

/// `cola doctor [--offline]`: rustc (wymagany), cargo/rustfmt/clippy/
/// rustdoc/make/cc (ostrzeżenia), zainstalowane targety rustc,
/// manifest/workspace projektu, osiągalność SWAPSRV (pomijana offline).
pub fn doctor_checks(root: &Path, offline: bool) -> Vec<DoctorCheck> {
    let mut checks = Vec::new();
    let rustc_path = rustc();
    let rustc_check = tool_check(
        "rustc",
        &rustc_path,
        true,
        "COLA native kompiluje przez rustc (COLA_RUSTC ustawia ścieżkę)",
    );
    // Edition 2024 wymaga rustc >= 1.85; starszy = ostrzeżenie, nie fail.
    if rustc_check.level == CheckLevel::Ok {
        if let Some(v) = rustc_check
            .detail
            .split_whitespace()
            .nth(1)
            .and_then(SemVer::parse)
        {
            if (v.major, v.minor) < (1, 85) {
                checks.push(DoctorCheck {
                    level: CheckLevel::Warn,
                    label: "rustc edition".into(),
                    detail: format!(
                        "rustc {}.{} < 1.85: edition2024 i nowsze zależności mogą się nie zbudować",
                        v.major, v.minor
                    ),
                });
            }
        }
    }
    checks.push(rustc_check);
    checks.push(tool_check(
        "cargo",
        Path::new("cargo"),
        false,
        "potrzebny tylko do delegacji cargo/--compat-cargo, nie do COLA native",
    ));
    checks.push(tool_check(
        "rustfmt",
        &toolchain_tool("rustfmt"),
        false,
        "cola fmt deleguje do rustfmt",
    ));
    checks.push(tool_check(
        "clippy-driver",
        &toolchain_tool("clippy-driver"),
        false,
        "cola clippy deleguje do clippy-driver",
    ));
    checks.push(tool_check(
        "rustdoc",
        &toolchain_tool("rustdoc"),
        false,
        "cola doc deleguje do rustdoc",
    ));
    checks.push(tool_check(
        "make",
        Path::new("make"),
        false,
        "cele Makefile delegowane do make",
    ));
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    checks.push(tool_check(
        "cc (linker)",
        Path::new(&cc),
        false,
        "linkowanie binarek/cdylib może wymagać linkera systemowego",
    ));
    // Zainstalowane targety: <sysroot>/lib/rustlib/<triple>
    if let Ok(out) = Command::new(&rustc_path)
        .args(["--print", "sysroot"])
        .output()
    {
        let sysroot = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let rustlib = Path::new(&sysroot).join("lib/rustlib");
        let mut targets: Vec<String> = fs::read_dir(&rustlib)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.contains('-'))
                    .collect()
            })
            .unwrap_or_default();
        targets.sort();
        checks.push(DoctorCheck {
            level: if targets.is_empty() {
                CheckLevel::Warn
            } else {
                CheckLevel::Ok
            },
            label: "rustc targets".into(),
            detail: if targets.is_empty() {
                format!("brak targetów w {}", rustlib.display())
            } else {
                targets.join(", ")
            },
        });
    }
    // Projekt
    if is_native_project(root) {
        match load_manifest(root) {
            Ok(m) => {
                let mut detail = format!("{} {} (edition {})", m.name, m.version, m.edition);
                if !m.workspace_members.is_empty() {
                    match load_workspace(root) {
                        Ok(members) => detail.push_str(&format!(
                            "; workspace: {}",
                            members
                                .iter()
                                .map(|x| x.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )),
                        Err(e) => checks.push(DoctorCheck {
                            level: CheckLevel::Fail,
                            label: "workspace".into(),
                            detail: e,
                        }),
                    }
                }
                for dep in &m.deps {
                    if let Some(rest) = dep.spec.strip_prefix("swapsrv:") {
                        if let Some((_, req)) = rest.split_once('@') {
                            if VersionReq::parse(req).is_err() && req != "latest" {
                                checks.push(DoctorCheck {
                                    level: CheckLevel::Fail,
                                    label: format!("zależność {}", dep.name),
                                    detail: format!("złe wymaganie semver w {:?}", dep.spec),
                                });
                            }
                        }
                    }
                }
                checks.push(DoctorCheck {
                    level: CheckLevel::Ok,
                    label: "manifest".into(),
                    detail,
                });
            }
            Err(e) => checks.push(DoctorCheck {
                level: CheckLevel::Fail,
                label: "manifest".into(),
                detail: e,
            }),
        }
    } else if root.join("Cargo.toml").is_file() {
        checks.push(DoctorCheck { level: CheckLevel::Warn, label: "manifest".into(),
            detail: "tylko Cargo.toml: cola deleguje do cargo (natywny jest Cola.rdza z blokiem package/workspace)".into() });
    } else {
        checks.push(DoctorCheck {
            level: CheckLevel::Warn,
            label: "manifest".into(),
            detail: format!("brak Cola.rdza/Cargo.toml w {}", root.display()),
        });
    }
    // SWAPSRV
    if offline {
        checks.push(DoctorCheck {
            level: CheckLevel::Warn,
            label: "SWAPSRV".into(),
            detail: "pominięto (--offline)".into(),
        });
    } else {
        let base = std::env::var("SWAPSRV_URL").unwrap_or_else(|_| "http://127.0.0.1:7421".into());
        let hostport = base
            .strip_prefix("http://")
            .unwrap_or(&base)
            .trim_end_matches('/');
        let reachable = hostport
            .parse::<std::net::SocketAddr>()
            .ok()
            .and_then(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(2)).ok())
            .is_some()
            || TcpStream::connect(hostport).is_ok();
        checks.push(DoctorCheck {
            level: if reachable {
                CheckLevel::Ok
            } else {
                CheckLevel::Warn
            },
            label: "SWAPSRV".into(),
            detail: format!(
                "{base} {}",
                if reachable {
                    "osiągalny"
                } else {
                    "nieosiągalny (zależności swapsrv: pójdą z cache albo --offline)"
                }
            ),
        });
    }
    checks
}

pub fn doctor_command(root: &Path, args: &[String]) -> Result<i32, String> {
    let opts = parse_options(args);
    let (text, code) = format_doctor(&doctor_checks(root, opts.offline));
    print!("{text}");
    Ok(code)
}

// --- cola doc ---

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Strona startowa dokumentacji workspace/projektu (target/cola/doc).
pub fn doc_index_html(entries: &[(String, String, Vec<String>)]) -> String {
    let mut items = String::new();
    for (name, version, deps) in entries {
        let crate_name = name.replace('-', "_");
        items.push_str(&format!(
            "<li><a href=\"{}/index.html\">{}</a> {}",
            html_escape(&crate_name),
            html_escape(name),
            html_escape(version)
        ));
        if !deps.is_empty() {
            items.push_str(&format!(" — zależności: {}", html_escape(&deps.join(", "))));
        }
        items.push_str("</li>\n");
    }
    format!(
        "<!DOCTYPE html>\n<html lang=\"pl\"><head><meta charset=\"utf-8\">\
             <title>cola doc</title></head><body><h1>Dokumentacja (cola doc)</h1>\
             <ul>\n{items}</ul></body></html>\n"
    )
}

/// Dokumentacja jednego manifestu: rustdoc na lib i binarkach,
/// z --extern zależności (chyba że --no-deps), wersją crate'a,
/// opcjonalnie --document-private-items. Zwraca (nazwa, wersja, deps).
fn doc_one(
    manifest: &Manifest,
    opts: &BuildOptions,
    out: &Path,
) -> Result<(String, String, Vec<String>), String> {
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    // rustdoc działa w cwd członka: ścieżka wyjścia musi być absolutna.
    let out_buf = out.canonicalize().unwrap_or_else(|_| out.to_path_buf());
    let out = out_buf.as_path();
    let (externs, dep_dirs) = if opts.doc_no_deps {
        (BTreeMap::new(), Vec::new())
    } else {
        let built = build_deps(manifest, opts, &mut BTreeSet::new(), false)?;
        (built.externs.clone(), built.dependency_dir_args())
    };
    let mut sources: Vec<(String, PathBuf)> = Vec::new();
    if let Some(lib) = &manifest.lib_path {
        sources.push((manifest.name.clone(), lib.clone()));
    }
    for (n, p) in &manifest.bins {
        if !sources.iter().any(|(x, _)| x == n) {
            sources.push((n.clone(), p.clone()));
        }
    }
    if sources.is_empty() {
        return Err(format!("cola doc: {} bez lib/bin", manifest.name));
    }
    for (name, src) in &sources {
        let mut a: Vec<String> = vec![
            "--edition".into(),
            manifest.edition.clone(),
            "--crate-name".into(),
            name.replace('-', "_"),
            "--crate-version".into(),
            manifest.version.clone(),
        ];
        if opts.doc_private {
            a.push("--document-private-items".into());
        }
        for (dep, rlib) in &externs {
            a.push("--extern".into());
            a.push(format!("{dep}={}", rlib.display()));
            if let Some(dir) = rlib.parent() {
                a.push("-L".into());
                a.push(format!("dependency={}", dir.display()));
            }
        }
        a.extend(dep_dirs.iter().cloned());
        a.push(src.to_string_lossy().into_owned());
        a.push("-o".into());
        a.push(out.to_string_lossy().into_owned());
        let code = run_cmd(&toolchain_tool("rustdoc"), &a, &manifest.root).map_err(|_| {
            "cola doc: brak rustdoc w PATH (cola doctor pokaże toolchain)".to_string()
        })?;
        if code != 0 {
            return Err(format!(
                "cola doc: rustdoc dla {name} zakończył się kodem {code}"
            ));
        }
    }
    Ok((
        manifest.name.clone(),
        manifest.version.clone(),
        manifest.deps.iter().map(|d| d.name.clone()).collect(),
    ))
}

fn open_in_browser(path: &Path) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "cmd"
    } else {
        "xdg-open"
    };
    let mut cmd = Command::new(opener);
    if cfg!(target_os = "windows") {
        cmd.args(["/C", "start", ""]);
    }
    let _ = cmd.arg(path).spawn();
}

/// build/run/test/bench jednego projektu (też pakiet główny
/// workspace). test/bench widzą dev-dependencies korzenia
/// (`opts.include_dev`), build/run nie.
/// Opcje cola test/bench jak w cargo.
#[derive(Debug, Default)]
struct TestOptions {
    lib: bool,
    bins: bool,
    bin: Option<String>,
    tests: bool,
    test: Option<String>,
    doc: bool,
    examples: bool,
    example: Option<String>,
    benches: bool,
    bench: Option<String>,
    all_targets: bool,
    no_run: bool,
    no_fail_fast: bool,
    filter: Option<String>,
    harness: Vec<String>,
}

fn parse_test_options(args: &[String], cmd: &str) -> Result<TestOptions, String> {
    let mut o = TestOptions::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            o.harness.extend(args[i + 1..].iter().cloned());
            break;
        }
        let (flag, inline_val) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let take_val = |i: &mut usize| -> Result<String, String> {
            if let Some(v) = &inline_val {
                return Ok(v.clone());
            }
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("cola {cmd}: {flag} wymaga wartości"))
        };
        match flag {
            "--lib" => o.lib = true,
            "--bins" => o.bins = true,
            "--bin" => o.bin = Some(take_val(&mut i)?),
            "--tests" => o.tests = true,
            "--test" => o.test = Some(take_val(&mut i)?),
            "--doc" => o.doc = true,
            "--examples" => o.examples = true,
            "--example" => o.example = Some(take_val(&mut i)?),
            "--benches" => o.benches = true,
            "--bench" => o.bench = Some(take_val(&mut i)?),
            "--all-targets" => o.all_targets = true,
            "--no-run" => o.no_run = true,
            "--no-fail-fast" => o.no_fail_fast = true,
            // Flagi już obsłużone przez parse_options / workspace.
            "--release"
            | "--offline"
            | "--all-features"
            | "--no-default-features"
            | "--workspace"
            | "--all"
            | "--locked"
            | "--frozen"
            | "--verbose"
            | "-v"
            | "--quiet"
            | "-q"
            | "--compat-cargo" => {}
            "--features" | "--target" | "-p" | "--package" | "--exclude" | "--color"
            | "--message-format" | "--profile" | "--jobs" | "-j" => {
                let _ = take_val(&mut i)?;
            }
            f if f.starts_with('-') && f.len() > 1 => {
                return Err(format!(
                    "cola {cmd}: nieznana flaga {f} (obsługiwane jak w cargo: --lib --bins --bin --tests --test --doc --examples --example --benches --bench --all-targets --no-run --no-fail-fast --features --all-features --no-default-features --release; argumenty harness po --)"
                ));
            }
            _ => {
                if o.filter.is_none() {
                    o.filter = Some(a.clone());
                } else {
                    o.harness.push(a.clone());
                }
            }
        }
        i += 1;
    }
    Ok(o)
}

/// Env kompilacji/uruchomienia testów jak w cargo: manifest,
/// build.rs oraz CARGO_BIN_EXE_<nazwa> dla każdej binarki
/// (env! w testach integracyjnych).
fn test_env(manifest: &Manifest, built: &Built, out: &Path) -> Vec<(String, String)> {
    let mut env = manifest_env(manifest);
    env.extend(built.script_env.iter().cloned());
    for (name, _) in &manifest.bins {
        env.push((
            format!("CARGO_BIN_EXE_{}", name.replace('-', "_")),
            out.join(name).to_string_lossy().into_owned(),
        ));
    }
    env
}

fn lib_extern_args(manifest: &Manifest, out: &Path) -> Vec<String> {
    if manifest.lib_path.is_none() {
        return Vec::new();
    }
    vec![
        "--extern".into(),
        format!(
            "{}={}",
            manifest.name.replace('-', "_"),
            out.join(format!(
                "lib{}-{}.rlib",
                manifest.name.replace('-', "_"),
                manifest.version
            ))
            .display()
        ),
        "-L".into(),
        format!("dependency={}", out.display()),
    ]
}

/// Kompiluje jeden cel --test (albo zwykły, gdy test=false).
#[allow(clippy::too_many_arguments)]
fn compile_target(
    root: &Path,
    manifest: &Manifest,
    opts: &BuildOptions,
    built: &Built,
    out: &Path,
    name: &str,
    src: &Path,
    dest: &Path,
    test: bool,
    with_lib: bool,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut a = base_args(manifest, opts, &built.test_externs());
    a.extend(built.dependency_dir_args());
    a.extend(built.script_args.clone());
    a.extend(built.link_args.clone());
    if with_lib {
        a.extend(lib_extern_args(manifest, out));
    }
    if test {
        a.push("--test".into());
    }
    a.extend([
        "--crate-name".into(),
        name.replace('-', "_"),
        src.to_string_lossy().into_owned(),
        "-o".into(),
        dest.to_string_lossy().into_owned(),
    ]);
    let env = test_env(manifest, built, out);
    if run_cmd_env(&rustc(), &a, root, &env)? != 0 {
        return Err(format!("cola: cel {name} nie kompiluje się"));
    }
    Ok(())
}

fn run_suite(
    root: &Path,
    manifest: &Manifest,
    built: &Built,
    out: &Path,
    label: &str,
    bin: &Path,
    harness: &[String],
) -> Result<i32, String> {
    println!("[cola:test] {label}");
    let env = test_env(manifest, built, out);
    let mode = crate::sandbox::resolve_mode(None)?;
    let spec = crate::sandbox::SandboxSpec::new(mode, root, Some(Duration::from_secs(3600)));
    let status = crate::sandbox::run(&spec, bin, harness, root, &env, "cola test")?;
    Ok(status.code().unwrap_or(1))
}

/// Doctesty jak w cargo: rustdoc --test na lib, z externami
/// zależności i cfg feature.
fn run_doctests(
    root: &Path,
    manifest: &Manifest,
    opts: &BuildOptions,
    built: &Built,
    out: &Path,
    filter: Option<&str>,
    harness: &[String],
) -> Result<i32, String> {
    let Some(lib) = &manifest.lib_path else {
        println!("[cola:test] doctesty: brak lib, pomijam");
        return Ok(0);
    };
    println!("[cola:test] doctesty {}", manifest.name);
    let mut a: Vec<String> = vec![
        "--test".into(),
        "--edition".into(),
        manifest.edition.clone(),
        "--crate-name".into(),
        manifest.name.replace('-', "_"),
    ];
    if let Ok(feats) = manifest.resolved_features(opts) {
        for f in feats {
            a.push("--cfg".into());
            a.push(format!("feature=\"{f}\""));
        }
    }
    for (name, path) in &built.test_externs() {
        a.push("--extern".into());
        a.push(format!("{name}={}", path.display()));
        if let Some(dir) = path.parent() {
            a.push("-L".into());
            a.push(format!("dependency={}", dir.display()));
        }
    }
    a.extend(built.dependency_dir_args());
    a.extend(lib_extern_args(manifest, out));
    a.push(lib.to_string_lossy().into_owned());
    if let Some(f) = filter {
        a.push("--test-args".into());
        a.push(f.to_string());
    }
    for h in harness {
        a.push("--test-args".into());
        a.push(h.clone());
    }
    let env = test_env(manifest, built, out);
    run_cmd_env(&toolchain_tool("rustdoc"), &a, root, &env).map_err(|_| {
        "cola test --doc: brak rustdoc w PATH (cola doctor pokaże toolchain)".to_string()
    })
}

fn project_build_command(
    root: &Path,
    manifest: &Manifest,
    opts: &BuildOptions,
    args: &[String],
    cmd: &str,
) -> Result<i32, String> {
    // Walidacja feature przed buildem: literówka to błąd od razu.
    manifest.resolved_features(opts)?;
    let built = build_project(manifest, opts, &mut BTreeSet::new(), true)?;
    write_lock(manifest, &built.lock)?;
    let out = profile_dir(manifest, opts);
    if cmd == "build" {
        // --examples/--all-targets/--example: przykłady też.
        let want_examples = opts.example.is_some()
            || args
                .iter()
                .any(|a| a == "--examples" || a == "--all-targets");
        if want_examples {
            for (name, src) in &manifest.examples {
                if opts.example.as_deref().map(|e| e != name).unwrap_or(false) {
                    continue;
                }
                compile_target(
                    root,
                    manifest,
                    opts,
                    &built,
                    &out,
                    name,
                    src,
                    &out.join("examples").join(name),
                    false,
                    true,
                )?;
            }
        }
        if args.iter().any(|a| a == "--all-targets") {
            for (name, src) in discover_targets(&root.join("tests")) {
                compile_target(
                    root,
                    manifest,
                    opts,
                    &built,
                    &out,
                    &name,
                    &src,
                    &out.join(format!("{name}-itest")),
                    true,
                    true,
                )?;
            }
            for (name, src) in discover_targets(&root.join("benches")) {
                compile_target(
                    root,
                    manifest,
                    opts,
                    &built,
                    &out,
                    &name,
                    &src,
                    &out.join(format!("{name}-bench")),
                    true,
                    true,
                )?;
            }
        }
        println!("cola build: {} -> {}", manifest.name, out.display());
        return Ok(0);
    }
    if cmd == "run" {
        if std::env::var_os("RDZA_SANDBOX_CLI").is_some() {
            return Err(
                "cola run: --sandbox applies to builds and tests, not to running the app; refusing to silently ignore it"
                    .into(),
            );
        }
        let run_args: Vec<String> = args
            .iter()
            .skip_while(|a| *a != "--")
            .skip(1)
            .cloned()
            .collect();
        let bin_path = if let Some(ex) = &opts.example {
            let (name, src) = manifest
                .examples
                .iter()
                .find(|(n, _)| n == ex)
                .ok_or_else(|| {
                    format!(
                        "cola run: brak przykładu {ex} (są: {})",
                        manifest
                            .examples
                            .iter()
                            .map(|(n, _)| n.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            let dest = out.join("examples").join(name);
            compile_target(
                root, manifest, opts, &built, &out, name, src, &dest, false, true,
            )?;
            dest
        } else if let Some(b) = &opts.bin {
            if !manifest.bins.iter().any(|(n, _)| n == b) {
                return Err(format!(
                    "cola run: brak binarki {b} (są: {})",
                    manifest
                        .bins
                        .iter()
                        .map(|(n, _)| n.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            out.join(b)
        } else {
            let (bin_name, _) = manifest
                .bins
                .first()
                .ok_or("cola run: brak bin w manifeście")?;
            out.join(bin_name)
        };
        let status = Command::new(&bin_path)
            .args(&run_args)
            .current_dir(root)
            .status()
            .map_err(|e| e.to_string())?;
        return Ok(status.code().unwrap_or(1));
    }
    // test | bench
    let topts = parse_test_options(args, cmd)?;
    let bench_mode = cmd == "bench";
    let any_selector = topts.lib
        || topts.bins
        || topts.bin.is_some()
        || topts.tests
        || topts.test.is_some()
        || topts.doc
        || topts.examples
        || topts.example.is_some()
        || topts.benches
        || topts.bench.is_some();
    let want_lib = topts.all_targets || topts.lib || !any_selector;
    let want_bins = topts.all_targets || topts.bins || topts.bin.is_some() || !any_selector;
    let want_tests =
        !bench_mode && (topts.all_targets || topts.tests || topts.test.is_some() || !any_selector);
    let want_doc = !bench_mode && (topts.all_targets || topts.doc || !any_selector);
    let want_examples =
        topts.all_targets || topts.examples || topts.example.is_some() || !any_selector;
    let want_benches = bench_mode || topts.all_targets || topts.benches || topts.bench.is_some();
    let run_benches = bench_mode || topts.benches || topts.bench.is_some();
    let mut harness: Vec<String> = Vec::new();
    if let Some(f) = &topts.filter {
        harness.push(f.clone());
    }
    harness.extend(topts.harness.iter().cloned());
    if bench_mode && !harness.iter().any(|a| a == "--bench") {
        harness.push("--bench".into());
    }
    let mut failures: Vec<String> = Vec::new();
    let mut first_code = 0;
    // (etykieta, binarka) zestawów do uruchomienia.
    let mut suites: Vec<(String, PathBuf)> = Vec::new();
    let mut compile = |label: String,
                       name: &str,
                       src: &Path,
                       dest: PathBuf,
                       test: bool,
                       with_lib: bool,
                       run: bool,
                       suites: &mut Vec<(String, PathBuf)>|
     -> Result<(), String> {
        match compile_target(
            root, manifest, opts, &built, &out, name, src, &dest, test, with_lib,
        ) {
            Ok(()) => {
                if run && !topts.no_run {
                    suites.push((label, dest));
                }
                Ok(())
            }
            Err(e) => {
                if topts.no_fail_fast {
                    failures.push(e);
                    Ok(())
                } else {
                    Err(e)
                }
            }
        }
    };
    // Zestaw bez #[test] w pliku (i bez mod) to 0 testów jak
    // w cargo; pomijamy kompilację (Translations: 57 binarek).
    let has_tests = |src: &Path| -> bool {
        fs::read_to_string(src)
            .map(|t| {
                t.contains("#[test]")
                    || t.contains("#[cfg(test)]")
                    || t.contains("mod ")
                    || t.contains("#[bench]")
            })
            .unwrap_or(true)
    };
    if want_lib {
        if let Some(lib) = &manifest.lib_path {
            let dest = out.join(format!("{}-lib-test", manifest.name.replace('-', "_")));
            compile(
                format!("lib {}", manifest.name),
                &manifest.name,
                lib,
                dest,
                true,
                false,
                true,
                &mut suites,
            )?;
        }
    }
    if want_bins {
        for (name, src) in &manifest.bins {
            if topts.bin.as_deref().map(|b| b != name).unwrap_or(false) {
                continue;
            }
            if !has_tests(src) {
                println!("[cola:test] bin {name}: 0 testów, pomijam kompilację zestawu");
                continue;
            }
            let dest = out.join(format!("{name}-bin-test"));
            compile(
                format!("bin {name}"),
                name,
                src,
                dest,
                true,
                true,
                true,
                &mut suites,
            )?;
        }
        if let Some(b) = &topts.bin {
            if !manifest.bins.iter().any(|(n, _)| n == b) {
                return Err(format!("cola {cmd}: brak binarki {b}"));
            }
        }
    }
    if want_tests {
        let its = discover_targets(&root.join("tests"));
        if let Some(t) = &topts.test {
            if !its.iter().any(|(n, _)| n == t) {
                return Err(format!(
                    "cola test: brak testu integracyjnego {t} (są: {})",
                    its.iter()
                        .map(|(n, _)| n.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        for (name, src) in &its {
            if topts.test.as_deref().map(|t| t != name).unwrap_or(false) {
                continue;
            }
            let dest = out.join(format!("{name}-itest"));
            compile(
                format!("tests/{name}"),
                name,
                src,
                dest,
                true,
                true,
                true,
                &mut suites,
            )?;
        }
    }
    if want_examples {
        for (name, src) in &manifest.examples {
            if topts.example.as_deref().map(|e| e != name).unwrap_or(false) {
                continue;
            }
            // Jak cargo test: przykłady kompilowane; konkretny
            // --example dodatkowo jako harness testowy.
            let specific = topts.example.is_some();
            let dest = if specific {
                out.join(format!("{name}-example-test"))
            } else {
                out.join("examples").join(name)
            };
            compile(
                format!("example {name}"),
                name,
                src,
                dest,
                specific,
                true,
                specific,
                &mut suites,
            )?;
        }
        if let Some(e) = &topts.example {
            if !manifest.examples.iter().any(|(n, _)| n == e) {
                return Err(format!("cola {cmd}: brak przykładu {e}"));
            }
        }
    }
    if want_benches {
        let benches = discover_targets(&root.join("benches"));
        if bench_mode && benches.is_empty() && suites.is_empty() {
            println!("cola bench: brak benches/*.rs (lib/bin bez #[bench] też puste)");
        }
        for (name, src) in &benches {
            if topts.bench.as_deref().map(|b| b != name).unwrap_or(false) {
                continue;
            }
            let dest = out.join(format!("{name}-bench"));
            compile(
                format!("bench {name}"),
                name,
                src,
                dest,
                true,
                true,
                run_benches,
                &mut suites,
            )?;
        }
        if let Some(b) = &topts.bench {
            if !benches.iter().any(|(n, _)| n == b) {
                return Err(format!("cola {cmd}: brak bencha {b}"));
            }
        }
    }
    for (label, bin) in &suites {
        let code = run_suite(root, manifest, &built, &out, label, bin, &harness)?;
        if code != 0 {
            if first_code == 0 {
                first_code = code;
            }
            failures.push(format!("{label}: kod {code}"));
            if !topts.no_fail_fast {
                return Ok(code);
            }
        }
    }
    if want_doc && !topts.no_run {
        let code = run_doctests(
            root,
            manifest,
            opts,
            &built,
            &out,
            topts.filter.as_deref(),
            &topts.harness,
        )?;
        if code != 0 {
            if first_code == 0 {
                first_code = code;
            }
            failures.push(format!("doctesty: kod {code}"));
        }
    }
    if !failures.is_empty() {
        eprintln!("cola {cmd}: niepowodzenia: {}", failures.join("; "));
        return Ok(if first_code != 0 { first_code } else { 1 });
    }
    Ok(0)
}

/// Główne wejście natywnego buildera: build|check|test|run|clean|doc|fmt|clippy|doctor.
pub fn native_command(root: &Path, cmd: &str, args: &[String]) -> Result<i32, String> {
    let mut opts = parse_options(args);
    // Dev-dependencies budowane tylko dla test/bench (jak cargo);
    // build/run/check/doc/clippy ich nie rozwiązują ani nie budują.
    opts.include_dev = matches!(cmd, "test" | "bench");
    if cmd == "doctor" {
        return doctor_command(root, args);
    }
    let manifest = load_manifest(root)?;
    // Workspace: build/check/test/clean/doc/fmt/clippy na członkach
    // (w kolejności zależności); -p wybiera jednego, --exclude pomija.
    // Pakiet główny (jeśli ma lib/bin) idzie na końcu jak członek.
    if !manifest.workspace_members.is_empty()
        && matches!(
            cmd,
            "build" | "check" | "test" | "bench" | "clean" | "doc" | "fmt" | "clippy"
        )
    {
        return workspace_command(root, &manifest, cmd, args, &opts);
    }
    if !manifest.workspace_members.is_empty() && cmd == "run" {
        // cola run -p CZŁONEK [--bin/--example ...] z korzenia.
        let members = load_workspace(root)?;
        let Some(pkg) = &opts.package else {
            return Err(format!(
                "cola run: workspace wymaga -p CZŁONEK (są: {})",
                members
                    .iter()
                    .map(|m| m.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        };
        let member = members
            .iter()
            .find(|m| &m.name == pkg)
            .ok_or_else(|| format!("cola run: brak członka {pkg}"))?;
        let member_args: Vec<String> = args
            .iter()
            .enumerate()
            .filter(|(i, a)| {
                !(matches!(a.as_str(), "-p" | "--package")
                    || a.starts_with("--package=")
                    || (*i > 0 && matches!(args[i - 1].as_str(), "-p" | "--package")))
            })
            .map(|(_, a)| a.clone())
            .collect();
        return native_command(&member.root, "run", &member_args);
    }
    if opts.compat_cargo {
        write_atomic_path(
            &root.join("Cargo.toml"),
            generate_cargo_toml(&manifest).as_bytes(),
        )
        .map_err(|e| e.to_string())?;
        eprintln!("[cola:native] --compat-cargo: wygenerowano Cargo.toml, deleguję do cargo");
        return Ok(-1); // sygnał dla cola.rs: deleguj do cargo
    }
    match cmd {
        "clean" => {
            let dir = root.join("target/cola");
            if dir.is_dir() {
                fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
            }
            println!("cola clean: usunięto target/cola");
            Ok(0)
        }
        "fmt" => {
            // rustfmt na wszystkich .rs projektu; --check jak w cargo.
            fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
                if let Ok(rd) = fs::read_dir(dir) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.is_dir() {
                            walk(&p, out);
                        } else if p.extension().is_some_and(|x| x == "rs") {
                            out.push(p);
                        }
                    }
                }
            }
            let mut files = Vec::new();
            for d in ["src", "tests", "benches", "examples"] {
                walk(&root.join(d), &mut files);
            }
            if root.join("build.rs").is_file() {
                files.push(root.join("build.rs"));
            }
            files.sort();
            let mut a: Vec<String> = vec!["--edition".into(), manifest.edition.clone()];
            if args.iter().any(|x| x == "--check") {
                a.push("--check".into());
            }
            a.extend(files.iter().map(|p| p.to_string_lossy().into_owned()));
            run_cmd(&toolchain_tool("rustfmt"), &a, root).map_err(|_| {
                "cola fmt: brak rustfmt w PATH (rustup component add rustfmt)".to_string()
            })
        }
        "clippy" => {
            // clippy-driver jako zamiennik rustc na lib/bin.
            let out = profile_dir(&manifest, &opts);
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let src = manifest
                .lib_path
                .clone()
                .or_else(|| manifest.bins.first().map(|(_, p)| p.clone()))
                .ok_or("cola clippy: brak lib/bin")?;
            let deps = build_deps(&manifest, &opts, &mut BTreeSet::new(), false)?;
            let mut a = base_args(&manifest, &opts, &deps.externs);
            a.extend(deps.dependency_dir_args());
            let (cfg_args, script_env) = own_build_script(&manifest, &opts, &deps.externs, &out)?;
            a.extend(cfg_args);
            a.extend([
                "--crate-type".into(),
                "rlib".into(),
                "--crate-name".into(),
                manifest.name.replace('-', "_"),
                src.to_string_lossy().into_owned(),
                "-o".into(),
                out.join("clippy.rlib").to_string_lossy().into_owned(),
            ]);
            // Flagi po `--` jak w cargo clippy -- -D warnings.
            if let Some(pos) = args.iter().position(|x| x == "--") {
                a.extend(args[pos + 1..].iter().cloned());
            }
            let mut env = manifest_env(&manifest);
            env.extend(script_env.iter().cloned());
            run_cmd_env(&toolchain_tool("clippy-driver"), &a, root, &env)
                .map_err(|_| "cola clippy: brak clippy-driver w PATH".to_string())
        }
        "doc" => {
            let out = root.join("target/cola/doc");
            let entry = doc_one(&manifest, &opts, &out)?;
            fs::write(out.join("index.html"), doc_index_html(&[entry]))
                .map_err(|e| e.to_string())?;
            let index = out.join("index.html");
            println!("cola doc: {}", index.display());
            if opts.doc_open {
                open_in_browser(&index);
            }
            Ok(0)
        }
        "check" => {
            // rustc --emit=metadata na lib/bin, bez linkowania.
            let deps = build_deps(&manifest, &opts, &mut BTreeSet::new(), false)?;
            let out = profile_dir(&manifest, &opts);
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let mut a = base_args(&manifest, &opts, &deps.externs);
            a.extend(deps.dependency_dir_args());
            let (cfg_args, script_env) = own_build_script(&manifest, &opts, &deps.externs, &out)?;
            a.extend(cfg_args);
            let src = manifest
                .lib_path
                .clone()
                .or_else(|| manifest.bins.first().map(|(_, p)| p.clone()))
                .ok_or("cola check: brak lib/bin")?;
            if manifest.lib_path.as_deref() == Some(src.as_path()) {
                a.extend(["--crate-type".into(), manifest.lib_crate_type.clone()]);
            }
            a.extend([
                "--emit=metadata".into(),
                "--crate-name".into(),
                manifest.name.replace('-', "_"),
                src.to_string_lossy().into_owned(),
                "-o".into(),
                out.join("check.rmeta").to_string_lossy().into_owned(),
            ]);
            let mut env = manifest_env(&manifest);
            env.extend(script_env.iter().cloned());
            run_cmd_env(&rustc(), &a, root, &env)
        }
        "build" | "run" | "test" | "bench" => {
            project_build_command(root, &manifest, &opts, args, cmd)
        }
        other => Err(format!("cola native: nieznana komenda {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cola-native-{}-{}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn manifest_parses_package_deps_features() {
        let dir = tempdir("manifest");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/lib.rs"), "pub fn x() {}").unwrap();
        fs::write(
            dir.join("Cola.rdza"),
            "package {\n name = \"app\"\n version = \"0.2.0\"\n edition = \"2021\"\n}\n\
             dependencies { pomoc = \"path:../pomoc\" }\n\
             features { default = [\"std\"] }\n",
        )
        .unwrap();
        let m = load_manifest(&dir).unwrap();
        assert_eq!(m.name, "app");
        assert_eq!(m.deps[0].spec, "path:../pomoc");
        assert_eq!(m.features_default, ["std"]);
        assert!(is_native_project(&dir));
        assert!(!dir.join("Cargo.toml").exists());
    }

    #[test]
    fn native_build_lib_bin_path_dep_no_cargo_toml() {
        let base = tempdir("build");
        let lib = base.join("pomoc");
        let app = base.join("app");
        fs::create_dir_all(lib.join("src")).unwrap();
        fs::create_dir_all(app.join("src")).unwrap();
        fs::write(lib.join("src/lib.rs"), "pub fn odpowiedz() -> i32 { 42 }\n").unwrap();
        fs::write(
            lib.join("Cola.rdza"),
            "package {\n name = \"pomoc\"\n version = \"0.1.0\"\n edition = \"2021\"\n}\n",
        )
        .unwrap();
        fs::write(
            app.join("src/main.rs"),
            "fn main() { println!(\"{}\", pomoc::odpowiedz()); }\n",
        )
        .unwrap();
        fs::write(
            app.join("Cola.rdza"),
            "package {\n name = \"app\"\n version = \"0.1.0\"\n edition = \"2021\"\n}\n\
             dependencies { pomoc = \"path:../pomoc\" }\n",
        )
        .unwrap();
        assert_eq!(native_command(&app, "build", &[]).unwrap(), 0);
        assert!(app.join("target/cola/debug/app").is_file());
        assert!(app.join("cola.lock.rdza").is_file());
        assert!(!app.join("Cargo.toml").exists());
        // Drugi build z cache.
        assert_eq!(native_command(&app, "build", &[]).unwrap(), 0);
        assert_eq!(native_command(&app, "run", &[]).unwrap(), 0);
        assert_eq!(native_command(&app, "check", &[]).unwrap(), 0);
        assert_eq!(native_command(&app, "clean", &[]).unwrap(), 0);
        assert!(!app.join("target/cola").exists());
    }

    #[test]
    fn relative_root_path_dep_resolves_absolute() {
        // Regresja: cola odpalana z katalogu projektu (root ".")
        // budowała zależność path:../../Translations ścieżką
        // ./../../Translations/src/lib.rs względem cwd zależności.
        let base = tempdir("relpath");
        let lib = base.join("Translations");
        let app = base.join("Programs/swapsrv");
        fs::create_dir_all(lib.join("src")).unwrap();
        fs::create_dir_all(app.join("src")).unwrap();
        fs::write(lib.join("src/lib.rs"), "pub fn odpowiedz() -> i32 { 42 }\n").unwrap();
        fs::write(
            lib.join("Cargo.rdza"),
            "package {\n name = \"translations\"\n version = \"0.4.0\"\n edition = \"2021\"\n}\n",
        )
        .unwrap();
        fs::write(
            app.join("src/main.rs"),
            "fn main() { println!(\"{}\", translations::odpowiedz()); }\n",
        )
        .unwrap();
        fs::write(
            app.join("Cargo.rdza"),
            "package {\n name = \"swapsrv\"\n version = \"0.1.0\"\n edition = \"2021\"\n}\n\
             dependencies { translations = \"path:../../Translations\" }\n",
        )
        .unwrap();
        // Względny root z komponentami .. (jak "." z katalogu projektu).
        let cwd = std::env::current_dir().unwrap();
        let mut rel = PathBuf::new();
        for _ in cwd.components() {
            rel.push("..");
        }
        rel.push(app.strip_prefix("/").unwrap());
        let m = load_manifest(&rel).unwrap();
        assert!(
            m.root.is_absolute(),
            "root nie bezwzględny: {}",
            m.root.display()
        );
        assert_eq!(m.root, app.canonicalize().unwrap());
        assert_eq!(
            native_command(&rel, "build", &["--release".into()]).unwrap(),
            0
        );
        assert!(app.join("target/cola/release/swapsrv").is_file());
        assert!(lib
            .join("target/cola/release/libtranslations-0.4.0.rlib")
            .is_file());
    }

    #[test]
    fn compat_cargo_only_on_flag() {
        let dir = tempdir("compat");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(
            dir.join("Cargo.rdza"),
            "package {\n name = \"x\"\n version = \"0.1.0\"\n edition = \"2021\"\n}\n",
        )
        .unwrap();
        assert_eq!(native_command(&dir, "build", &[]).unwrap(), 0);
        assert!(!dir.join("Cargo.toml").exists());
        let code = native_command(&dir, "build", &["--compat-cargo".into()]).unwrap();
        assert_eq!(code, -1);
        assert!(dir.join("Cargo.toml").is_file());
    }
    #[test]
    fn semver_req_caret_tilde_ranges_wildcard() {
        let avail: Vec<String> = [
            "0.1.0",
            "0.2.0",
            "1.2.0",
            "1.2.9",
            "1.3.0",
            "2.0.0",
            "2.1.0-beta.1",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let r = |req: &str| resolve_version(req, &avail).unwrap();
        assert_eq!(r("1.2.0").as_deref(), Some("1.2.0")); // gołe x.y.z = dokładna
        assert_eq!(r("^1.2").as_deref(), Some("1.3.0"));
        assert_eq!(r("1.2").as_deref(), Some("1.3.0")); // gołe częściowe = caret
        assert_eq!(r("~1.2.0").as_deref(), Some("1.2.9"));
        assert_eq!(r(">=1.2,<1.3").as_deref(), Some("1.2.9"));
        assert_eq!(r("1.x").as_deref(), Some("1.3.0"));
        assert_eq!(r("^0.1").as_deref(), Some("0.1.0")); // caret 0.x trzyma minor
        assert_eq!(r("*").as_deref(), Some("2.0.0")); // bez prerelease
        assert_eq!(r("latest").as_deref(), Some("2.0.0"));
        assert_eq!(r(">=2.1.0-beta.1").as_deref(), Some("2.1.0-beta.1"));
        assert_eq!(r("^3"), None);
        assert!(VersionReq::parse("^^1").is_err());
        assert!(SemVer::parse("1.0.0").unwrap() > SemVer::parse("1.0.0-rc.1").unwrap());
    }

    #[test]
    fn swapsrv_versions_parse_metadata_json() {
        let json = r#"{"name":"modul","versions":[{"version":"0.1.0","file":"a.rlib"},{"version":"1.2.0","file":"b.rlib"}]}"#;
        assert_eq!(parse_swapsrv_versions(json), ["0.1.0", "1.2.0"]);
        assert!(parse_swapsrv_versions("{}").is_empty());
    }

    #[test]
    fn workspace_build_order_package_and_doc() {
        let base = tempdir("workspace");
        for (dir, name, extra) in [
            ("pomoc", "pomoc", ""),
            (
                "app",
                "app",
                "dependencies { pomoc = \"workspace:pomoc@^0.1\" }\n",
            ),
        ] {
            fs::create_dir_all(base.join(dir).join("src")).unwrap();
            fs::write(base.join(dir).join("Cola.rdza"), format!(
                "package {{\n name = \"{name}\"\n version = \"0.1.0\"\n edition = \"2021\"\n}}\n{extra}")).unwrap();
        }
        fs::write(
            base.join("pomoc/src/lib.rs"),
            "/// Pomoc.\npub fn odpowiedz() -> i32 { 42 }\n",
        )
        .unwrap();
        fs::write(
            base.join("app/src/main.rs"),
            "fn main() { println!(\"{}\", pomoc::odpowiedz()); }\n",
        )
        .unwrap();
        fs::write(
            base.join("Cola.rdza"),
            "workspace {\n members = [\"app\", \"pomoc\"]\n}\n",
        )
        .unwrap();
        assert!(is_workspace(&base) && is_native_project(&base));
        let members = load_workspace(&base).unwrap();
        let order = workspace_build_order(&members).unwrap();
        assert_eq!(members[order[0]].name, "pomoc"); // zależność pierwsza
        assert_eq!(native_command(&base, "build", &[]).unwrap(), 0);
        assert!(base.join("app/target/cola/debug/app").is_file());
        assert!(base.join("cola.lock.rdza").is_file());
        // -p wybiera jednego członka; zły członek = błąd z listą.
        assert_eq!(
            native_command(&base, "build", &["-p".into(), "pomoc".into()]).unwrap(),
            0
        );
        assert!(native_command(&base, "build", &["-p".into(), "nie-ma".into()]).is_err());
        // doc workspace: indeks + strony członków (gdy rustdoc jest).
        if probe_tool(Path::new("rustdoc"), "--version").is_some() {
            assert_eq!(
                native_command(&base, "doc", &["--no-deps".into()]).unwrap(),
                0
            );
            let index = fs::read_to_string(base.join("target/cola/doc/index.html")).unwrap();
            assert!(index.contains("pomoc") && index.contains("app"));
            assert!(base.join("target/cola/doc/pomoc/index.html").is_file());
        }
        assert_eq!(native_command(&base, "clean", &[]).unwrap(), 0);
        assert!(!base.join("app/target/cola").exists());
    }

    #[test]
    fn doctor_format_and_checks() {
        let (text, code) = format_doctor(&[
            DoctorCheck {
                level: CheckLevel::Ok,
                label: "rustc".into(),
                detail: "rustc 1.85".into(),
            },
            DoctorCheck {
                level: CheckLevel::Warn,
                label: "make".into(),
                detail: "brak".into(),
            },
        ]);
        assert_eq!(code, 0);
        assert!(text.contains("[ok]") && text.contains("1 ok, 1 warn, 0 fail"));
        let (_, code) = format_doctor(&[DoctorCheck {
            level: CheckLevel::Fail,
            label: "rustc".into(),
            detail: "brak".into(),
        }]);
        assert_eq!(code, 1);
        // Prawdziwe sprawdzenie: rustc jest (testy nim kompilują).
        let checks = doctor_checks(&tempdir("doctor"), true);
        assert!(checks
            .iter()
            .any(|c| c.label == "rustc" && c.level == CheckLevel::Ok));
        assert!(checks.iter().any(|c| c.label == "SWAPSRV"));
    }

    #[test]
    fn doc_index_escapes_and_links() {
        let html = doc_index_html(&[("a<b".into(), "0.1.0".into(), vec!["pomoc".into()])]);
        assert!(html.contains("a&lt;b") && !html.contains("a<b/index.html"));
        assert!(html.contains("pomoc"));
    }

    #[test]
    fn offline_swapsrv_resolves_from_cache() {
        let base = tempdir("offline");
        fs::create_dir_all(base.join("src")).unwrap();
        fs::create_dir_all(base.join("target/cola/deps/modul-1.2.0")).unwrap();
        fs::create_dir_all(base.join("target/cola/deps/modul-1.5.0")).unwrap();
        fs::write(base.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(
            base.join("Cola.rdza"),
            "package {\n name = \"app\"\n version = \"0.1.0\"\n edition = \"2021\"\n}\n",
        )
        .unwrap();
        let m = load_manifest(&base).unwrap();
        let opts = BuildOptions {
            offline: true,
            ..Default::default()
        };
        assert_eq!(
            resolve_swapsrv(&m, &opts, "modul", "^1.2").unwrap(),
            "1.5.0"
        );
        assert!(resolve_swapsrv(&m, &opts, "modul", "^2").is_err());
        assert!(resolve_swapsrv(&m, &opts, "../etc", "*").is_err());
    }

    #[test]
    fn dev_dependencies_only_for_test_and_bench() {
        let base = tempdir("devdeps");
        // Zwykła pomoc v1 i dev-pomoc o tej samej nazwie crate'a,
        // ale innej wersji/API: testy widzą dev, lib widzi zwykłą.
        for (dir, version, value, extra) in [
            ("pomoc", "0.1.0", 1, ""),
            (
                "pomoc-dev",
                "0.2.0",
                2,
                // Dev-dependencies zależności path są ignorowane
                // (jak w cargo), nawet gdy wskazują w próżnię.
                "dev-dependencies { zepsuta = \"path:../nie-ma\" }\n",
            ),
        ] {
            fs::create_dir_all(base.join(dir).join("src")).unwrap();
            fs::write(
                base.join(dir).join("src/lib.rs"),
                format!("pub fn odpowiedz() -> i32 {{ {value} }}\n"),
            )
            .unwrap();
            fs::write(
                base.join(dir).join("Cola.rdza"),
                format!(
                    "package {{\n name = \"pomoc\"\n version = \"{version}\"\n edition = \"2021\"\n}}\n{extra}"
                ),
            )
            .unwrap();
        }
        let app = base.join("app");
        fs::create_dir_all(app.join("src")).unwrap();
        fs::create_dir_all(app.join("tests")).unwrap();
        fs::create_dir_all(app.join("benches")).unwrap();
        fs::write(
            app.join("src/lib.rs"),
            "pub fn odpowiedz() -> i32 { pomoc::odpowiedz() }\n\
             #[cfg(test)]\nmod tests {\n    #[test]\n    fn dev_widoczna_w_testach() {\n        assert_eq!(pomoc::odpowiedz(), 2);\n    }\n}\n",
        )
        .unwrap();
        fs::write(
            app.join("tests/integ.rs"),
            "#[test]\nfn integ() {\n    assert_eq!(pomoc::odpowiedz(), 2);\n    assert_eq!(app::odpowiedz(), 1);\n}\n",
        )
        .unwrap();
        fs::write(
            app.join("benches/bench.rs"),
            "#[test]\nfn bench_like() {\n    assert_eq!(pomoc::odpowiedz(), 2);\n}\n",
        )
        .unwrap();
        fs::write(
            app.join("Cola.rdza"),
            "package {\n name = \"app\"\n version = \"0.1.0\"\n edition = \"2021\"\n}\n\
             dependencies { pomoc = \"path:../pomoc\" }\n\
             dev-dependencies { pomoc = \"path:../pomoc-dev\" }\n",
        )
        .unwrap();
        let m = load_manifest(&app).unwrap();
        assert_eq!(m.dev_deps.len(), 1);
        assert_eq!(m.dev_deps[0].spec, "path:../pomoc-dev");
        let dev_rlib = base.join("pomoc-dev/target/cola/debug/libpomoc-0.2.0.rlib");
        // build i check: dev-dependency ani rozwiązywana, ani budowana.
        assert_eq!(native_command(&app, "build", &[]).unwrap(), 0);
        assert!(!dev_rlib.exists(), "build zbudował dev-dependency");
        let lock = fs::read_to_string(app.join("cola.lock.rdza")).unwrap();
        assert!(!lock.contains("pomoc-dev"), "lock po build ma dev: {lock}");
        assert_eq!(native_command(&app, "check", &[]).unwrap(), 0);
        assert!(!dev_rlib.exists(), "check zbudował dev-dependency");
        // test: dev zbudowana i nadpisuje zwykłą o tej samej nazwie
        // w kompilacji testów; lib dalej linkuje zwykłą (integ).
        assert_eq!(native_command(&app, "test", &[]).unwrap(), 0);
        assert!(dev_rlib.is_file(), "test nie zbudował dev-dependency");
        let lock = fs::read_to_string(app.join("cola.lock.rdza")).unwrap();
        assert!(lock.contains("pomoc-dev"), "lock po test bez dev: {lock}");
        // bench: też buduje dev (po wyczyszczeniu jej artefaktu).
        fs::remove_dir_all(base.join("pomoc-dev/target")).unwrap();
        assert_eq!(native_command(&app, "bench", &[]).unwrap(), 0);
        assert!(dev_rlib.is_file(), "bench nie zbudował dev-dependency");
        // build po test/bench dalej działa na zwykłej zależności.
        assert_eq!(native_command(&app, "build", &[]).unwrap(), 0);
    }

    #[test]
    fn build_script_sees_features_and_rustc_env() {
        let dir = tempdir("buildscript");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("build.rs"),
            "#[cfg(feature = \"x\")]\nfn main() {\n    let out = std::env::var(\"OUT_DIR\").unwrap();\n    let path = format!(\"{out}/gen.rs\");\n    std::fs::write(&path, \"pub fn wartosc() -> i32 { 9 }\\n\").unwrap();\n    println!(\"cargo:rustc-env=GEN_PATH={path}\");\n}\n#[cfg(not(feature = \"x\"))]\nfn main() { panic!(\"build.rs bez cfg feature x\"); }\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            "include!(env!(\"GEN_PATH\"));\n#[cfg(test)]\nmod tests { #[test] fn t() { assert_eq!(super::wartosc(), 9); } }\n",
        )
        .unwrap();
        fs::write(
            dir.join("Cola.rdza"),
            "package {\n name = \"app\"\n version = \"0.1.0\"\n edition = \"2021\"\n}\nfeatures { default = [\"x\"] }\n",
        )
        .unwrap();
        assert_eq!(native_command(&dir, "build", &[]).unwrap(), 0);
        assert_eq!(native_command(&dir, "test", &[]).unwrap(), 0);
    }

    #[test]
    fn cargo_toml_only_project_builds_and_tests_natively() {
        // Projekt tylko z Cargo.toml: cola nie deleguje do cargo.
        let dir = tempdir("cargotoml");
        fs::create_dir_all(dir.join("src/bin")).unwrap();
        fs::create_dir_all(dir.join("tests")).unwrap();
        fs::create_dir_all(dir.join("examples")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.3.0\"\nedition = \"2021\"\n\n\
             [features]\ndefault = [\"std\"]\nstd = []\nextra = [\"std\"]\n\n\
             [dependencies]\nserde = { version = \"1\", features = [\"derive\"], optional = true }\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            "/// ```\n/// assert_eq!(fixture::odpowiedz(), 42);\n/// ```\n\
             pub fn odpowiedz() -> i32 { 42 }\n\
             #[cfg(test)]\nmod tests { #[test] fn t() { assert_eq!(super::odpowiedz(), 42); } }\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/main.rs"),
            "fn main() { println!(\"{}\", fixture::odpowiedz()); }\n",
        )
        .unwrap();
        fs::write(dir.join("src/bin/drugi.rs"), "fn main() {}\n").unwrap();
        fs::write(
            dir.join("tests/integ.rs"),
            "#[test]\nfn integ() {\n    assert_eq!(fixture::odpowiedz(), 42);\n    assert!(std::path::Path::new(env!(\"CARGO_BIN_EXE_fixture\")).is_file());\n    assert!(std::path::Path::new(env!(\"CARGO_BIN_EXE_drugi\")).is_file());\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("examples/przyklad.rs"),
            "fn main() { println!(\"{}\", fixture::odpowiedz()); }\n",
        )
        .unwrap();
        assert!(is_native_project(&dir));
        let m = load_manifest(&dir).unwrap();
        assert_eq!(m.name, "fixture");
        assert_eq!(m.bins.len(), 2, "autodiscovery src/bin: {:?}", m.bins);
        assert_eq!(m.examples.len(), 1);
        assert!(m.deps[0].optional);
        assert_eq!(m.deps[0].spec, "crates:serde@1+derive");
        // test: lib + biny + integracja + doctest + przykład.
        assert_eq!(native_command(&dir, "test", &[]).unwrap(), 0);
        // Filtr i selektory jak w cargo.
        assert_eq!(
            native_command(&dir, "test", &["--lib".into(), "t".into()]).unwrap(),
            0
        );
        assert_eq!(native_command(&dir, "test", &["--doc".into()]).unwrap(), 0);
        assert_eq!(
            native_command(&dir, "run", &["--example".into(), "przyklad".into()]).unwrap(),
            0
        );
        assert_eq!(
            native_command(&dir, "run", &["--bin".into(), "drugi".into()]).unwrap(),
            0
        );
        // Nieznana feature i flaga to błąd, nie delegacja do cargo.
        assert!(native_command(&dir, "build", &["--features".into(), "brak".into()]).is_err());
        assert!(native_command(&dir, "test", &["--bogus".into()]).is_err());
        // --all-features włącza optional serde: nie testujemy sieci,
        // tylko rozwiązanie feature.
        let opts = parse_options(&["--all-features".to_string()]);
        let feats = m.resolved_features(&opts).unwrap();
        assert!(feats.contains("extra") && feats.contains("std"));
        let opts = parse_options(&["--no-default-features".to_string()]);
        assert!(m.resolved_features(&opts).unwrap().is_empty());
    }

    #[test]
    fn test_options_parse_like_cargo() {
        let args: Vec<String> = [
            "--no-fail-fast",
            "--test",
            "integ",
            "filtr",
            "--",
            "--nocapture",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let o = parse_test_options(&args, "test").unwrap();
        assert!(o.no_fail_fast);
        assert_eq!(o.test.as_deref(), Some("integ"));
        assert_eq!(o.filter.as_deref(), Some("filtr"));
        assert_eq!(o.harness, ["--nocapture"]);
        assert!(parse_test_options(&["--bogus".to_string()], "test").is_err());
    }

    #[test]
    fn cargo_directives_reject_injection() {
        assert!(parse_cargo_directives("cargo:rustc-flags=-Clinker=/tmp/evil\n").is_err());
        assert!(parse_cargo_directives("cargo:rustc-flags=-l ssl -L /usr/lib\n").is_ok());
        assert!(parse_cargo_directives("cargo:rustc-env=LD_PRELOAD=/tmp/evil.so\n").is_err());
        assert!(parse_cargo_directives("cargo:rustc-env=PATH=/tmp\n").is_err());
        assert!(parse_cargo_directives("cargo:rustc-env=GEN_PATH=/tmp/gen.rs\n").is_ok());
        assert!(parse_cargo_directives("cargo:rustc-cfg=feature=\"x\"\n").is_ok());
        assert!(parse_cargo_directives("cargo:rustc-cfg=x\" )\n").is_err());
        assert!(!valid_link_arg("-Clinker=/tmp/evil"));
        assert!(valid_link_arg("-lssl"));
    }

    #[test]
    fn cola_lock_versions_parse() {
        let text = "root {\n name = \"app\"\n version = \"0.1.0\"\n}\n\
                    package {\n name = \"serde\"\n version = \"1.0.200\"\n source = \"crates:serde@^1\"\n}\n\
                    package {\n name = \"modul\"\n version = \"1.2.0\"\n source = \"swapsrv:modul@^1\"\n}\n";
        let lock = parse_cola_lock_versions(text);
        assert_eq!(lock["serde"], ["1.0.200"]);
        assert_eq!(lock["modul"], ["1.2.0"]);
    }
}
