use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn usage() -> ExitCode {
    usage_to(true);
    ExitCode::from(2)
}

fn usage_to(err: bool) {
    let text = format!(
        "mouldc — kompilator języka MOULD do Rusta\n\
        mouldc build plik.mould [-o binarka] [--release]\n\
        mouldc run plik.mould [argumenty...]\n\
        mouldc check plik.mould\n\
        mouldc emit plik.mould [-o plik.rs]\n\
        mouldc fmt plik.mould [--check] [-o plik.mould]\n\
        mouldc suggest [prefiks] [--file plik.mould] [--json]\n\
        mouldc -h | --help\n\
        mouldc --version\n"
    );
    if err {
        eprint!("{text}");
    } else {
        print!("{text}");
    }
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}
fn rustc(rs: &Path, out: &Path, release: bool) -> Result<(), String> {
    let mut cmd = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()));
    cmd.arg("--edition=2021");
    if release {
        cmd.arg("-O");
    }
    let status = cmd
        .arg(rs)
        .arg("-o")
        .arg(out)
        .status()
        .map_err(|e| format!("cannot start rustc: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("rustc failed".into())
    }
}
fn temp_rs(stem: &str) -> PathBuf {
    std::env::temp_dir().join(format!("mouldc-{}-{stem}.rs", std::process::id()))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        return usage();
    };
    if cmd == "--version" || cmd == "version" {
        println!("mouldc {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if cmd == "--help" || cmd == "-h" || cmd == "help" {
        usage_to(false);
        return ExitCode::SUCCESS;
    }
    if matches!(cmd, "build" | "run" | "check" | "emit" | "fmt" | "suggest")
        && matches!(args.get(1).map(|s| s.as_str()), Some("-h" | "--help"))
    {
        usage_to(false);
        return ExitCode::SUCCESS;
    }
    if cmd == "fmt" {
        return cmd_fmt(&args[1..]);
    }
    if cmd == "suggest" {
        return cmd_suggest(&args[1..]);
    }
    let Some(file) = args.get(1) else {
        return usage();
    };
    let path = Path::new(file);
    let source = match read(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("mouldc: {e}");
            return ExitCode::FAILURE;
        }
    };
    let rust = match mould::compile_to_rust(&source) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("mouldc: {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("app")
        .to_string();
    let mut output: Option<PathBuf> = None;
    let mut release = false;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                i += 1;
                output = args.get(i).map(PathBuf::from);
            }
            "--release" => release = true,
            "--" => {
                rest.extend_from_slice(&args[i + 1..]);
                break;
            }
            other => rest.push(other.to_string()),
        }
        i += 1;
    }
    match cmd {
        "check" => {
            println!("{file}: OK");
            ExitCode::SUCCESS
        }
        "emit" => match output {
            Some(p) => match std::fs::write(&p, rust) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    ExitCode::FAILURE
                }
            },
            None => {
                print!("{rust}");
                ExitCode::SUCCESS
            }
        },
        "build" => {
            let rs = temp_rs(&stem);
            if let Err(e) = std::fs::write(&rs, &rust) {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
            let out = output.unwrap_or_else(|| PathBuf::from(&stem));
            let r = rustc(&rs, &out, release);
            let _ = std::fs::remove_file(&rs);
            match r {
                Ok(()) => {
                    println!("zbudowano {}", out.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "run" => {
            let rs = temp_rs(&stem);
            let bin = std::env::temp_dir().join(format!("mouldc-{}-{stem}", std::process::id()));
            if let Err(e) = std::fs::write(&rs, &rust) {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
            if let Err(e) = rustc(&rs, &bin, release) {
                eprintln!("mouldc: {e}");
                let _ = std::fs::remove_file(&rs);
                return ExitCode::FAILURE;
            }
            let status = Command::new(&bin).args(&rest).status();
            let _ = std::fs::remove_file(&rs);
            let _ = std::fs::remove_file(&bin);
            match status {
                Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
                Err(e) => {
                    eprintln!("mouldc: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => usage(),
    }
}

fn cmd_fmt(args: &[String]) -> ExitCode {
    let mut check = false;
    let mut output: Option<PathBuf> = None;
    let mut file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => check = true,
            "-o" | "--output" => {
                i += 1;
                output = args.get(i).map(PathBuf::from);
            }
            other if !other.starts_with('-') && file.is_none() => file = Some(other.to_string()),
            other => {
                eprintln!("mouldc fmt: nieznana opcja {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let Some(file) = file else { return usage() };
    let source = match read(Path::new(&file)) {
        Ok(source) => source,
        Err(e) => {
            eprintln!("mouldc: {e}");
            return ExitCode::FAILURE;
        }
    };
    let formatted = match mould::format_source(&source) {
        Ok(formatted) => formatted,
        Err(e) => {
            eprintln!("mouldc: {file}: {e}");
            return ExitCode::FAILURE;
        }
    };
    if check {
        if formatted == source {
            println!("{file}: sformatowany");
            ExitCode::SUCCESS
        } else {
            eprintln!("{file}: wymaga formatowania (mouldc fmt {file})");
            ExitCode::FAILURE
        }
    } else {
        let target = output.unwrap_or_else(|| PathBuf::from(&file));
        match std::fs::write(&target, formatted) {
            Ok(()) => {
                println!("sformatowano {}", target.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("mouldc: {e}");
                ExitCode::FAILURE
            }
        }
    }
}

fn json_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn cmd_suggest(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut file: Option<String> = None;
    let mut prefix = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--file" => {
                i += 1;
                file = args.get(i).cloned();
            }
            other if !other.starts_with('-') => {
                if !prefix.is_empty() {
                    prefix.push(' ');
                }
                prefix.push_str(other);
            }
            other => {
                eprintln!("mouldc suggest: nieznana opcja {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let source = match &file {
        Some(path) => match read(Path::new(path)) {
            Ok(source) => Some(source),
            Err(e) => {
                eprintln!("mouldc: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    // Prefiks z spacją traktujemy jak linię edytora (kontekst),
    // pojedyncze słowo jak prefiks dopełnienia.
    let suggestions = if prefix.contains(' ') || prefix.contains('{') {
        mould::suggest_in_line(&prefix, source.as_deref())
    } else {
        mould::suggest(&prefix, source.as_deref())
    };
    if json {
        let items: Vec<String> = suggestions
            .iter()
            .map(|s| {
                format!(
                    "{{\"text\":\"{}\",\"kind\":\"{}\",\"detail\":\"{}\"}}",
                    json_escape(&s.text),
                    s.kind,
                    json_escape(&s.detail)
                )
            })
            .collect();
        println!("[{}]", items.join(","));
    } else {
        for s in &suggestions {
            println!("{}\t{}\t{}", s.text, s.kind, s.detail);
        }
    }
    ExitCode::SUCCESS
}
