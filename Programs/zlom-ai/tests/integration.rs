use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use zlom_ai::config::{validate_ollama_url, Lang};
use zlom_ai::{ask, doctor, explain_command, history, suggest, Config};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "zlom-ai-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_bin(args: &[&str], history_path: &PathBuf, stdin: Option<&str>) -> (bool, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zlom-ai"));
    cmd.arg("--history-file")
        .arg(history_path)
        .args(args)
        .env_remove("ZLOM_AI_OLLAMA")
        .env_remove("ZLOM_AI_OLLAMA_MODEL")
        .env_remove("ZLOM_AI_MODEL_FILE")
        .env_remove("ZLOM_AI_KNOWLEDGE_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn library_ask_explain_suggest_doctor() {
    let a = ask("czym jest SWAPSRV?", Lang::Pl, &[]);
    assert!(a.text.contains("serwer modułów"), "{}", a.text);

    let e = explain_command("cargo test --release 2> blad.log", Lang::Pl);
    assert!(e.text.contains("builder"), "{}", e.text);
    assert!(e.text.contains("stderr"), "{}", e.text);

    let s = suggest("permission denied", None, Lang::Pl);
    assert!(s.iter().any(|x| x.contains("chmod +x")), "{s:?}");

    let mut config = Config::from_env();
    config.ollama_url = None;
    config.model_file = None;
    config.knowledge_file = None;
    config.no_history = true;
    let checks = doctor(&config, false, Lang::Pl);
    assert!(!zlom_ai::doctor::has_fail(&checks), "{checks:?}");
}

#[test]
fn ollama_url_loopback_only() {
    assert!(validate_ollama_url("http://127.0.0.1:11434").is_ok());
    assert!(validate_ollama_url("http://localhost:11434").is_ok());
    assert!(validate_ollama_url("http://[::1]:11434").is_ok());
    assert!(validate_ollama_url("http://example.com:11434").is_err());
    assert!(validate_ollama_url("https://127.0.0.1:11434").is_err());
}

#[test]
fn cli_ask_history_doctor_explain_suggest() {
    let dir = temp_dir("cli");
    let hist = dir.join("history.rdza");

    let (ok, out, _) = run_bin(&["-h"], &hist, None);
    assert!(ok && out.contains("explain command"), "{out}");

    let (ok, out, _) = run_bin(&["ask", "czym", "jest", "RDZA?"], &hist, None);
    assert!(ok && out.contains("menedżer pakietów"), "{out}");

    let (ok, out, _) = run_bin(&["explain", "command", "ls", "-la"], &hist, None);
    assert!(ok && out.contains("listuje"), "{out}");

    let (ok, out, _) = run_bin(&["suggest", "command not found"], &hist, None);
    assert!(ok && out.contains("command -v"), "{out}");

    let (ok, out, _) = run_bin(&["doctor"], &hist, None);
    assert!(ok && out.contains("zero sieci"), "{out}");

    // Historia: 3 wpisy (ask/explain/suggest), prawa 0600.
    let entries = history::load(&hist, 10).unwrap();
    assert_eq!(entries.len(), 3, "{entries:?}");
    #[cfg(unix)]
    assert_eq!(history::mode(&hist), Some(0o600));

    let (ok, out, _) = run_bin(&["history"], &hist, None);
    assert!(ok && out.contains("[ask]"), "{out}");
    let (ok, _, _) = run_bin(&["history", "clear"], &hist, None);
    assert!(ok && history::load(&hist, 10).unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_chat_and_no_history_and_json() {
    let dir = temp_dir("chat");
    let hist = dir.join("history.rdza");
    let (ok, out, _) = run_bin(&["chat"], &hist, Some("czym jest MOULD?\n/exit\n"));
    assert!(ok && out.contains("język"), "{out}");
    assert_eq!(history::load(&hist, 10).unwrap().len(), 1);

    let (ok, out, _) = run_bin(
        &["--no-history", "--json", "ask", "what is COLA?"],
        &hist,
        None,
    );
    assert!(
        ok && out.contains("\"source\":\"local-knowledge\""),
        "{out}"
    );
    assert_eq!(
        history::load(&hist, 10).unwrap().len(),
        1,
        "--no-history nie zapisuje"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_remote_ollama_rejected_without_network() {
    let dir = temp_dir("remote");
    let hist = dir.join("history.rdza");
    let (ok, _out, err) = run_bin(
        &[
            "--ollama",
            "http://example.com:11434",
            "--ollama-model",
            "x",
            "ask",
            "hej",
        ],
        &hist,
        None,
    );
    assert!(!ok);
    assert!(err.contains("loopback"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_ollama_localhost_mock() {
    // Mock ollamy na loopback: jeden request, odpowiedź JSON.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 8192];
        let n = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..n]).into_owned();
        assert!(request.contains("POST /api/generate"), "{request}");
        assert!(request.contains("test-model"), "{request}");
        let body = "{\"model\":\"test-model\",\"response\":\"Odpowiedź z lokalnego modelu.\",\"done\":true}";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).unwrap();
    });

    let dir = temp_dir("ollama");
    let hist = dir.join("history.rdza");
    let url = format!("http://127.0.0.1:{port}");
    let (ok, out, err) = run_bin(
        &[
            "--ollama",
            &url,
            "--ollama-model",
            "test-model",
            "ask",
            "hej",
        ],
        &hist,
        None,
    );
    server.join().unwrap();
    assert!(ok, "{err}");
    assert!(out.contains("Odpowiedź z lokalnego modelu"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_model_and_knowledge_files_and_mould() {
    let dir = temp_dir("files");
    let hist = dir.join("history.rdza");
    let model = dir.join("model.gguf");
    std::fs::write(&model, b"GGUF-fake").unwrap();
    let knowledge = dir.join("wiedza.txt");
    std::fs::write(&knowledge, "sekretny temat => lokalna odpowiedź\n").unwrap();

    let (ok, out, err) = run_bin(
        &[
            "--model-file",
            model.to_str().unwrap(),
            "--knowledge-file",
            knowledge.to_str().unwrap(),
            "doctor",
        ],
        &hist,
        None,
    );
    assert!(ok, "{err}");
    assert!(out.contains("model.gguf"), "{out}");
    assert!(out.contains("1 wpisów"), "{out}");

    let (ok, out, _) = run_bin(
        &[
            "--knowledge-file",
            knowledge.to_str().unwrap(),
            "ask",
            "sekretny temat?",
        ],
        &hist,
        None,
    );
    assert!(ok && out.contains("lokalna odpowiedź"), "{out}");

    let example = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/asystent.mould");
    let (ok, out, err) = run_bin(&["mould", "check", example.to_str().unwrap()], &hist, None);
    assert!(ok && out.contains("ok"), "{out} {err}");

    // Brakujący plik modelu = FAIL w doctor (kod != 0).
    let (ok, out, _) = run_bin(
        &["--model-file", "/nie/ma/model.gguf", "doctor"],
        &hist,
        None,
    );
    assert!(!ok && out.contains("FAIL"), "{out}");

    let _ = std::fs::remove_dir_all(&dir);
}
