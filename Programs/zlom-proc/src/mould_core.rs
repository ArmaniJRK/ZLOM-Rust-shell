//! Rdzeń MOULD obok rdzenia Rust: osadzony parser/kompilator języka
//! MOULD (crate `mould` + frontend Translations), kształty `mould`,
//! capability deklarowane w źródle, uruchamianie `.mould` przez
//! kompilację do Rusta i rustc. Rdzeń Rust aplikacji zostaje bez zmian.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Limit źródła .mould czytane z pliku (jak parser MOULD: 2 MiB);
/// samo read_to_string wczytywało dowolnie duży plik/FIFO.
const MAX_SOURCE: u64 = 2 * 1024 * 1024;

fn read_source_file(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: nie jest zwykłym plikiem", path.display()));
    }
    if meta.len() > MAX_SOURCE {
        return Err(format!("{}: źródło za duże (limit 2 MiB)", path.display()));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut text = String::new();
    file.take(MAX_SOURCE + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if text.len() as u64 > MAX_SOURCE {
        return Err(format!("{}: źródło za duże (limit 2 MiB)", path.display()));
    }
    Ok(text)
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Prywatny katalog tymczasowy 0700 o losowej nazwie tworzonej
/// atomowo: przewidywalna nazwa + create_dir_all podążały za
/// podstawionym symlinkiem i wykonywały cudzy binarny plik.
fn private_temp_dir() -> Result<TempDir, String> {
    for _ in 0..16 {
        let mut buf = [0u8; 8];
        let suffix =
            match std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)) {
                Ok(()) => buf.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                Err(_) => format!(
                    "{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0)
                ),
            };
        let dir = std::env::temp_dir().join(format!("mould-core-{suffix}"));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => return Ok(TempDir(dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("nie mogę utworzyć unikalnego katalogu tymczasowego".into())
}

/// Uruchamia proces z limitem czasu i wyjścia (1 MiB na strumień):
/// program MOULD w nieskończonej pętli albo zalewający stdout nie
/// zawiesi/zje pamięci hosta.
fn run_capped(cmd: &mut Command, timeout: Duration) -> Result<(bool, String, String), String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.take(1024 * 1024 + 1).read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = err_pipe.as_mut() {
            let _ = pipe.take(1024 * 1024 + 1).read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("przekroczony limit czasu {} s", timeout.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    if stdout.len() > 1024 * 1024 || stderr.len() > 1024 * 1024 {
        return Err("wyjście programu przekracza limit 1 MiB".into());
    }
    Ok((
        status.success(),
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    ))
}

/// Wbudowane źródło rdzenia MOULD obok rdzenia Rust: kształty
/// opisujące proces i usługę tak, jak widzi je zlom-proc. Rust
/// czyta /proc i wysyła sygnały; MOULD opisuje dane i reguły,
/// a użytkownik może dopisać własne programy .mould i uruchamiać
/// je przez `zlom-proc mould check|info|emit|run plik.mould`.
pub const CORE_SOURCE: &str = "manifest {\n    name = \"zlom-proc\"\n    permissions = fs_read\n}\nmould Proces {\n    pid: int;\n    ppid: int;\n    nice: int;\n    rss_kb: int;\n}\nmould Usluga {\n    pid: int;\n    aktywna: int;\n}\nfn main[] {\n    let p = Proces[100, 1, 0, 2048];\n    print[p.pid + p.rss_kb];\n}\n";

#[derive(Debug, Clone, PartialEq)]
pub struct MouldInfo {
    pub manifest_name: Option<String>,
    pub capabilities: Vec<String>,
    pub shapes: Vec<String>,
}

/// Parsuje i waliduje źródło MOULD (kształty, typy, capability).
pub fn check_source(source: &str) -> Result<MouldInfo, String> {
    let (program, info, _shapes) = mould::parse_with_info(source)?;
    mould::check(&program)?;
    Ok(MouldInfo {
        manifest_name: info.manifest_name,
        capabilities: info.capabilities,
        shapes: info.shapes,
    })
}

pub fn check_file(path: &Path) -> Result<MouldInfo, String> {
    let source = read_source_file(path)?;
    check_source(&source)
}

/// Kompiluje MOULD do źródła Rusta (rdzeń MOULD -> IR -> Rust).
pub fn compile_rust(source: &str) -> Result<String, String> {
    mould::compile_to_rust(source)
}

/// Tłumaczy MOULD na dowolny język Translations przez wspólny IR.
pub fn translate_to(source: &str, to: translations::Language) -> Result<String, String> {
    translations::translate(source, translations::Language::Mould, to).map_err(|e| e.to_string())
}

/// Uruchamia program MOULD: kompilacja do Rusta, rustc, wykonanie.
/// Zwraca stdout programu.
pub fn run_source(source: &str) -> Result<String, String> {
    let rust = compile_rust(source)?;
    let dir = private_temp_dir()?;
    let rs = dir.0.join("program.rs");
    let bin = dir.0.join("program");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        use std::io::Write as _;
        let mut file = opts.open(&rs).map_err(|e| e.to_string())?;
        file.write_all(rust.as_bytes()).map_err(|e| e.to_string())?;
    }
    let (ok, _, stderr) = run_capped(
        Command::new("rustc")
            .arg("-Awarnings")
            .arg("-o")
            .arg(&bin)
            .arg(&rs),
        Duration::from_secs(60),
    )
    .map_err(|e| format!("rustc: {e}"))?;
    if !ok {
        return Err(stderr);
    }
    let (ok, stdout, stderr) = run_capped(&mut Command::new(&bin), Duration::from_secs(10))?;
    if !ok {
        return Err(stderr);
    }
    Ok(stdout)
}

pub fn run_file(path: &Path) -> Result<String, String> {
    let source = read_source_file(path)?;
    run_source(&source)
}

/// Wspólna obsługa komendy `mould check|info|emit|run plik.mould`.
pub fn mould_command(args: &[String]) -> Result<String, String> {
    let (cmd, file) = match args {
        [cmd, file] => (cmd.as_str(), file.as_str()),
        _ => return Err("usage: mould check|info|emit|run <plik.mould>".into()),
    };
    let path = Path::new(file);
    match cmd {
        "check" => {
            check_file(path)?;
            Ok(format!("{file}: ok"))
        }
        "info" => {
            let info = check_file(path)?;
            Ok(format!(
                "manifest: {}\ncapabilities: {}\nshapes: {}",
                info.manifest_name.as_deref().unwrap_or("-"),
                if info.capabilities.is_empty() {
                    "-".into()
                } else {
                    info.capabilities.join(", ")
                },
                if info.shapes.is_empty() {
                    "-".into()
                } else {
                    info.shapes.join(", ")
                }
            ))
        }
        "emit" => {
            let source = read_source_file(path)?;
            compile_rust(&source)
        }
        "run" => run_file(path),
        other => Err(format!("nieznana akcja mould {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "manifest {\n    name = \"app\"\n    permissions = fs_read\n}\nmould Punkt {\n    x: int;\n    y: int;\n}\nfn main[] {\n    let p = Punkt[20, 22];\n    print[p.x + p.y];\n}\n";

    #[test]
    fn mould_core_check_shapes_capabilities() {
        let info = check_source(SRC).unwrap();
        assert_eq!(info.manifest_name.as_deref(), Some("app"));
        assert_eq!(info.capabilities, vec!["fs_read"]);
        assert_eq!(info.shapes, vec!["Punkt"]);
        // capability bez deklaracji odrzucona przez rdzeń MOULD
        assert!(
            check_source("fn main[] { print[read_file[\"/etc/hosts\"]]; }").is_err()
                || compile_rust("fn main[] { print[read_file[\"/etc/hosts\"]]; }").is_err()
        );
    }

    #[test]
    fn embedded_core_source_checks() {
        let info = check_source(CORE_SOURCE).unwrap();
        assert_eq!(info.manifest_name.as_deref(), Some("zlom-proc"));
        assert_eq!(info.shapes, vec!["Proces", "Usluga"]);
        let rust = compile_rust(CORE_SOURCE).unwrap();
        assert!(rust.contains("struct Proces"), "{rust}");
    }

    #[test]
    fn mould_core_compile_and_translate() {
        let rust = compile_rust(SRC).unwrap();
        assert!(rust.contains("struct Punkt"), "{rust}");
        let py = translate_to(SRC, translations::Language::Python).unwrap();
        assert!(py.contains("class Punkt"), "{py}");
    }
}
