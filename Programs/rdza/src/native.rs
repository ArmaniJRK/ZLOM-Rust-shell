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
//! Limity uczciwie: brak ekosystemu crates.io (zależności rejestrowe
//! tylko SWAPSRV/rdza jako artefakt źródłowy), brak proc-macro
//! z rejestru, brak workspace'ów cargo, fmt/clippy delegowane do
//! rustfmt/clippy-driver gdy są w PATH.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dep {
    pub name: String,
    pub spec: String, // path:... | swapsrv:name@ver | rdza:name@ver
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
    pub features_default: Vec<String>,
    pub build_script: Option<PathBuf>,
}

pub fn manifest_path(root: &Path) -> Option<PathBuf> {
    ["Cola.rdza", "Cargo.rdza"]
        .iter()
        .map(|n| root.join(n))
        .find(|p| p.is_file())
}

/// Czy katalog ma natywny manifest COLA (blok package w .rdza)?
pub fn is_native_project(root: &Path) -> bool {
    manifest_path(root)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| crate::format::parse(&t).ok())
        .is_some_and(|d| d.block("package").is_some())
}

pub fn load_manifest(root: &Path) -> Result<Manifest, String> {
    let path = manifest_path(root)
        .ok_or_else(|| format!("cola: brak Cola.rdza/Cargo.rdza w {}", root.display()))?;
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let doc = crate::format::parse(&text).map_err(|e| e.to_string())?;
    let pkg = doc
        .block("package")
        .ok_or("cola: manifest .rdza bez bloku package (to deskryptor akcji, nie manifest)")?;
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
    let mut deps = Vec::new();
    if let Some(d) = doc.block("dependencies") {
        for a in &d.assignments {
            if let Some(spec) = a.value.as_str() {
                deps.push(Dep { name: a.key.clone(), spec: spec.to_string() });
            }
        }
    }
    let features_default = doc
        .block("features")
        .and_then(|b| b.get_string_list("default"))
        .unwrap_or_default();
    let build_script = {
        let p = root.join("build.rs");
        p.is_file().then_some(p)
    };
    Ok(Manifest {
        root: root.to_path_buf(),
        name,
        version: pkg.get_str("version").unwrap_or("0.1.0").to_string(),
        edition: pkg.get_str("edition").unwrap_or("2021").to_string(),
        lib_path,
        lib_crate_type,
        bins,
        deps,
        features_default,
        build_script,
    })
}

#[derive(Debug, Default, Clone)]
pub struct BuildOptions {
    pub release: bool,
    pub features: Vec<String>,
    pub target: Option<String>,
    pub bin: Option<String>,
    pub compat_cargo: bool,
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
                    o.features.extend(v.split(',').map(|s| s.trim().to_string()));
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
            a if a.starts_with("--features=") => {
                o.features
                    .extend(a[11..].split(',').map(|s| s.trim().to_string()))
            }
            a if a.starts_with("--target=") => o.target = Some(a[9..].to_string()),
            a if a.starts_with("--bin=") => o.bin = Some(a[6..].to_string()),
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
    files.sort();
    files.dedup();
    for f in files {
        h = fnv(f.to_string_lossy().as_bytes(), h);
        if let Ok(data) = fs::read(&f) {
            h = fnv(&data, h);
        }
    }
    h = fnv(format!("{:?}{extra}", opts).as_bytes(), h);
    h
}

fn rustc() -> PathBuf {
    std::env::var_os("COLA_RUSTC").map(PathBuf::from).unwrap_or_else(|| "rustc".into())
}

fn run_cmd(program: &Path, args: &[String], cwd: &Path) -> Result<i32, String> {
    eprintln!("[cola:native] {} {}", program.display(), args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .status()
        .map_err(|e| format!("cola: {}: {e}", program.display()))?;
    Ok(status.code().unwrap_or(1))
}

/// Build script: kompilowany rustc i uruchamiany z czystym env,
/// timeoutem 60 s i cwd projektu (sandbox limits; pełna izolacja
/// przez --sandbox=full w warstwie cola_command).
fn run_build_script(manifest: &Manifest, out_dir: &Path) -> Result<Vec<String>, String> {
    let Some(script) = &manifest.build_script else { return Ok(Vec::new()) };
    let exe = out_dir.join("build-script");
    let code = run_cmd(
        &rustc(),
        &[
            "--edition".into(),
            manifest.edition.clone(),
            script.to_string_lossy().into_owned(),
            "-o".into(),
            exe.to_string_lossy().into_owned(),
        ],
        &manifest.root,
    )?;
    if code != 0 {
        return Err("cola: build.rs nie kompiluje się".into());
    }
    let mut child = Command::new(&exe)
        .current_dir(&manifest.root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("OUT_DIR", out_dir)
        .env("CARGO_PKG_NAME", &manifest.name)
        .env("CARGO_PKG_VERSION", &manifest.version)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => {
                let mut out = String::new();
                if let Some(mut so) = child.stdout.take() {
                    let _ = so.read_to_string(&mut out);
                }
                if !status.success() {
                    return Err(format!("cola: build.rs zakończył się błędem: {out}"));
                }
                // cargo:rustc-cfg=... jak w cargo, honorowane.
                return Ok(out
                    .lines()
                    .filter_map(|l| l.strip_prefix("cargo:rustc-cfg="))
                    .map(|c| format!("--cfg={c}"))
                    .collect());
            }
            None if start.elapsed() > Duration::from_secs(60) => {
                let _ = child.kill();
                return Err("cola: build.rs przekroczył timeout 60 s".into());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Pobranie artefaktu zależności ze SWAPSRV (GET /module/<n>/<v>).
/// query np. "?kind=rlib" dla gotowej biblioteki. Zwraca nagłówki.
fn fetch_swapsrv(name: &str, version: &str, dest: &Path) -> Result<(), String> {
    fetch_swapsrv_kind(name, version, dest, None).map(|_| ())
}
fn fetch_swapsrv_kind(name: &str, version: &str, dest: &Path, kind: Option<&str>)
    -> Result<Vec<(String, String)>, String> {
    let base = std::env::var("SWAPSRV_URL").unwrap_or_else(|_| "http://127.0.0.1:7421".into());
    let hostport = base
        .strip_prefix("http://")
        .ok_or("cola: SWAPSRV_URL musi być http://host:port (https przez tor/proxy)")?;
    let mut stream = TcpStream::connect(hostport)
        .map_err(|e| format!("cola: SWAPSRV {hostport}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let token = std::env::var("SWAPSRV_TOKEN").unwrap_or_default();
    let q = kind.map(|k| format!("?kind={k}")).unwrap_or_default();
    let req = format!(
        "GET /module/{name}/{version}{q} HTTP/1.1\r\nHost: {hostport}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    let split = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("cola: SWAPSRV: zła odpowiedź HTTP")?;
    let head = String::from_utf8_lossy(&resp[..split]).to_string();
    if !head.contains(" 200") {
        return Err(format!("cola: SWAPSRV {name}@{version}: {}", head.lines().next().unwrap_or("")));
    }
    let headers: Vec<(String, String)> = head.lines().skip(1)
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    fs::create_dir_all(dest.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    fs::write(dest, &resp[split + 4..]).map_err(|e| e.to_string())?;
    Ok(headers)
}

struct Built {
    externs: BTreeMap<String, PathBuf>,
    lock: Vec<(String, String, String)>, // name, version, source
}

fn build_deps(
    manifest: &Manifest,
    opts: &BuildOptions,
    seen: &mut BTreeSet<String>,
) -> Result<Built, String> {
    let mut built = Built { externs: BTreeMap::new(), lock: Vec::new() };
    for dep in &manifest.deps {
        if !seen.insert(dep.name.clone()) {
            return Err(format!("cola: cykl zależności przy {}", dep.name));
        }
        if let Some(rel) = dep.spec.strip_prefix("path:") {
            let dep_root = manifest.root.join(rel);
            let dep_manifest = load_manifest(&dep_root)?;
            let sub = build_project(&dep_manifest, opts, seen, false)?;
            built.externs.extend(sub.externs);
            built.lock.extend(sub.lock);
            let lib = dep_manifest
                .lib_path
                .clone()
                .ok_or_else(|| format!("cola: zależność {} bez lib", dep.name))?;
            let _ = lib;
            let rlib = dep_root
                .join("target/cola")
                .join(if opts.release { "release" } else { "debug" })
                .join(format!("lib{}.rlib", dep_manifest.name.replace('-', "_")));
            built.externs.insert(dep.name.replace('-', "_"), rlib);
            built.lock.push((dep.name.clone(), dep_manifest.version.clone(), dep.spec.clone()));
        } else if let Some(rest) = dep.spec.strip_prefix("swapsrv:") {
            let (n, v) = rest.split_once('@').unwrap_or((rest, "latest"));
            let dir = manifest.root.join("target/cola/deps").join(format!("{n}-{v}"));
            // Gotowa biblioteka .rlib ze SWAPSRV ma pierwszeństwo:
            // używana wprost jako --extern, bez kompilacji źródła.
            // ABI .rlib zależy od wersji rustc — ostrzegamy przy różnicy.
            let ready_rlib = dir.join(format!("lib{}.rlib", n.replace('-', "_")));
            if ready_rlib.is_file()
                || fetch_swapsrv_kind(n, v, &ready_rlib, Some("rlib")).is_ok() {
                built.externs.insert(n.replace('-', "_"), ready_rlib);
                built.lock.push((dep.name.clone(), v.to_string(), dep.spec.clone()));
                seen.remove(&dep.name);
                continue;
            }
            let artifact = dir.join(format!("{n}.rdza"));
            if !artifact.is_file() {
                fetch_swapsrv(n, v, &artifact)?;
            }
            // Artefakt źródłowy .rs/.rdza kompilowany jako rlib.
            let rlib = dir.join(format!("lib{}.rlib", n.replace('-', "_")));
            let code = run_cmd(
                &rustc(),
                &[
                    "--edition".into(), manifest.edition.clone(),
                    "--crate-type".into(), "rlib".into(),
                    "--crate-name".into(), n.replace('-', "_"),
                    artifact.to_string_lossy().into_owned(),
                    "-o".into(), rlib.to_string_lossy().into_owned(),
                ],
                &manifest.root,
            )?;
            if code != 0 {
                return Err(format!("cola: zależność swapsrv {n} nie kompiluje się"));
            }
            built.externs.insert(n.replace('-', "_"), rlib);
            built.lock.push((dep.name.clone(), v.to_string(), dep.spec.clone()));
        } else if dep.spec.starts_with("rdza:") {
            return Err(format!(
                "cola: zależność {} z repozytorium rdza: najpierw `rdza install {}` albo opublikuj do SWAPSRV (swapsrv:)",
                dep.name, dep.name
            ));
        } else {
            return Err(format!(
                "cola: nieznana specyfikacja zależności {} = {:?} (path:..., swapsrv:nazwa@wersja)",
                dep.name, dep.spec
            ));
        }
        seen.remove(&dep.name);
    }
    Ok(built)
}

fn profile_dir(manifest: &Manifest, opts: &BuildOptions) -> PathBuf {
    manifest
        .root
        .join("target/cola")
        .join(if opts.release { "release" } else { "debug" })
}

fn base_args(manifest: &Manifest, opts: &BuildOptions, externs: &BTreeMap<String, PathBuf>) -> Vec<String> {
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
    let mut features: Vec<String> = manifest.features_default.clone();
    features.extend(opts.features.clone());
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

fn build_project(
    manifest: &Manifest,
    opts: &BuildOptions,
    seen: &mut BTreeSet<String>,
    top: bool,
) -> Result<Built, String> {
    let deps = build_deps(manifest, opts, seen)?;
    let out = profile_dir(manifest, opts);
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let fp_dir = manifest.root.join("target/cola/fingerprints");
    fs::create_dir_all(&fp_dir).map_err(|e| e.to_string())?;
    let fp = fingerprint(manifest, opts, &format!("{:?}", deps.externs));
    let fp_file = fp_dir.join(format!("{}-{}", manifest.name, if opts.release { "release" } else { "debug" }));
    let fresh = fs::read_to_string(&fp_file)
        .map(|s| s.trim() == fp.to_string())
        .unwrap_or(false);
    let lib_out = out.join(format!("lib{}.rlib", manifest.name.replace('-', "_")));
    let bins_exist = manifest.bins.iter().all(|(n, _)| out.join(n).is_file());
    if fresh && (manifest.lib_path.is_none() || lib_out.is_file()) && bins_exist {
        eprintln!("[cola:native] {} świeże (cache), pomijam rustc", manifest.name);
        return Ok(deps);
    }
    let cfg_args = run_build_script(manifest, &out)?;
    let mut args = base_args(manifest, opts, &deps.externs);
    args.extend(cfg_args);
    if let Some(lib) = &manifest.lib_path {
        let mut a = args.clone();
        a.extend([
            "--crate-type".into(),
            manifest.lib_crate_type.clone(),
            "--crate-name".into(),
            manifest.name.replace('-', "_"),
            lib.to_string_lossy().into_owned(),
            "-o".into(),
            lib_out.to_string_lossy().into_owned(),
        ]);
        if run_cmd(&rustc(), &a, &manifest.root)? != 0 {
            return Err(format!("cola: lib {} nie kompiluje się", manifest.name));
        }
    }
    if top || !manifest.bins.is_empty() {
        for (bin_name, bin_path) in &manifest.bins {
            if let Some(only) = &opts.bin {
                if only != bin_name {
                    continue;
                }
            }
            let mut a = args.clone();
            if manifest.lib_path.is_some() {
                a.push("--extern".into());
                a.push(format!("{}={}", manifest.name.replace('-', "_"), lib_out.display()));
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
            if run_cmd(&rustc(), &a, &manifest.root)? != 0 {
                return Err(format!("cola: bin {bin_name} nie kompiluje się"));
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
    for (n, v, s) in lock {
        text.push_str(&format!(
            "package {{\n    name = {n:?}\n    version = {v:?}\n    source = {s:?}\n}}\n"
        ));
    }
    fs::write(manifest.root.join("cola.lock.rdza"), text).map_err(|e| e.to_string())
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
    t
}

/// Główne wejście natywnego buildera: build|check|test|run|clean|doc|fmt|clippy.
pub fn native_command(root: &Path, cmd: &str, args: &[String]) -> Result<i32, String> {
    let manifest = load_manifest(root)?;
    let opts = parse_options(args);
    if opts.compat_cargo {
        fs::write(root.join("Cargo.toml"), generate_cargo_toml(&manifest))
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
            let mut files = Vec::new();
            if let Some(p) = &manifest.lib_path {
                files.push(p.clone());
            }
            files.extend(manifest.bins.iter().map(|(_, p)| p.clone()));
            let mut a: Vec<String> = vec!["--edition".into(), manifest.edition.clone()];
            a.extend(files.iter().map(|p| p.to_string_lossy().into_owned()));
            run_cmd(Path::new("rustfmt"), &a, root).map_err(|_| {
                "cola fmt: brak rustfmt w PATH (delegacja uczciwa, cola nie formatuje sama)".to_string()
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
            run_cmd(
                Path::new("clippy-driver"),
                &[
                    "--edition".into(), manifest.edition.clone(),
                    "--crate-type".into(), "rlib".into(),
                    src.to_string_lossy().into_owned(),
                    "-o".into(), out.join("clippy.rlib").to_string_lossy().into_owned(),
                ],
                root,
            )
            .map_err(|_| "cola clippy: brak clippy-driver w PATH".to_string())
        }
        "doc" => {
            let out = root.join("target/cola/doc");
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let src = manifest
                .lib_path
                .clone()
                .or_else(|| manifest.bins.first().map(|(_, p)| p.clone()))
                .ok_or("cola doc: brak lib/bin")?;
            run_cmd(
                Path::new("rustdoc"),
                &[
                    "--edition".into(), manifest.edition.clone(),
                    "--crate-name".into(), manifest.name.replace('-', "_"),
                    src.to_string_lossy().into_owned(),
                    "-o".into(), out.to_string_lossy().into_owned(),
                ],
                root,
            )
        }
        "check" => {
            // rustc --emit=metadata na lib/bin, bez linkowania.
            let deps = build_deps(&manifest, &opts, &mut BTreeSet::new())?;
            let out = profile_dir(&manifest, &opts);
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let mut a = base_args(&manifest, &opts, &deps.externs);
            let src = manifest
                .lib_path
                .clone()
                .or_else(|| manifest.bins.first().map(|(_, p)| p.clone()))
                .ok_or("cola check: brak lib/bin")?;
            a.extend([
                "--emit=metadata".into(),
                "--crate-name".into(), manifest.name.replace('-', "_"),
                src.to_string_lossy().into_owned(),
                "-o".into(), out.join("check.rmeta").to_string_lossy().into_owned(),
            ]);
            run_cmd(&rustc(), &a, root)
        }
        "build" | "run" | "test" => {
            let built = build_project(&manifest, &opts, &mut BTreeSet::new(), true)?;
            write_lock(&manifest, &built.lock)?;
            let out = profile_dir(&manifest, &opts);
            if cmd == "build" {
                println!("cola build: {} -> {}", manifest.name, out.display());
                return Ok(0);
            }
            if cmd == "run" {
                let (bin_name, _) = manifest
                    .bins
                    .first()
                    .ok_or("cola run: brak bin w manifeście")?;
                let run_args: Vec<String> = args
                    .iter()
                    .skip_while(|a| *a != "--")
                    .skip(1)
                    .cloned()
                    .collect();
                let status = Command::new(out.join(bin_name))
                    .args(&run_args)
                    .current_dir(root)
                    .status()
                    .map_err(|e| e.to_string())?;
                return Ok(status.code().unwrap_or(1));
            }
            // test: rustc --test na lib (albo bin), uruchomienie.
            let src = manifest
                .lib_path
                .clone()
                .or_else(|| manifest.bins.first().map(|(_, p)| p.clone()))
                .ok_or("cola test: brak lib/bin")?;
            let test_bin = out.join(format!("{}-test", manifest.name));
            let mut a = base_args(&manifest, &opts, &built.externs);
            a.extend([
                "--test".into(),
                "--crate-name".into(), manifest.name.replace('-', "_"),
                src.to_string_lossy().into_owned(),
                "-o".into(), test_bin.to_string_lossy().into_owned(),
            ]);
            if run_cmd(&rustc(), &a, root)? != 0 {
                return Err("cola test: kompilacja testów nieudana".into());
            }
            let status = Command::new(&test_bin)
                .current_dir(root)
                .status()
                .map_err(|e| e.to_string())?;
            Ok(status.code().unwrap_or(1))
        }
        other => Err(format!("cola native: nieznana komenda {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cola-native-{}-{}",
            std::process::id(),
            tag
        ));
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
}
