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
        .env("SWAPSRV_AUTOSTART", "0")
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

#[test]
fn cli_test_modules_apps_learn_teach_unknown_index() {
    let dir = temp_dir("learn");
    let hist = dir.join("history.rdza");

    let (ok, out, err) = run_bin(&["test", "modules"], &hist, None);
    assert!(
        ok && out.contains("cx80") && out.contains("rdza-cola"),
        "{out} {err}"
    );
    let (ok, out, _) = run_bin(&["test", "apps"], &hist, None);
    assert!(ok && out.contains("buggy-rust"), "{out}");

    // teach -> ask odpowiada z nauczonego wpisu
    let (ok, out, err) = run_bin(
        &["learn", "teach", "ulubiony kolor => zielony jak pleśń"],
        &hist,
        None,
    );
    assert!(ok, "{out} {err}");
    let (ok, out, _) = run_bin(&["ask", "jaki jest ulubiony kolor?"], &hist, None);
    assert!(ok && out.contains("zielony"), "{out}");
    let (ok, out, _) = run_bin(&["learn", "good"], &hist, None);
    assert!(ok && out.contains("good"), "{out}");

    // pytanie bez odpowiedzi -> kolejka niewiadomych
    let (ok, out, _) = run_bin(&["ask", "jaka jest stolica Mongolii?"], &hist, None);
    assert!(ok && out.contains("niewiadomych"), "{out}");
    let (ok, out, _) = run_bin(&["learn", "unknown"], &hist, None);
    assert!(ok && out.contains("Mongolii"), "{out}");

    // indeks BM25 z przykładowego README, ask podaje źródło
    let root = dir.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("README.md"),
        "# Projekt\nKwantowyxyz to unikalny termin testowy indeksu.\n",
    )
    .unwrap();
    let (ok, out, err) = run_bin(&["learn", "index", root.to_str().unwrap()], &hist, None);
    assert!(ok && out.contains("indeks BM25"), "{out} {err}");
    let (ok, out, _) = run_bin(&["ask", "co to kwantowyxyz?"], &hist, None);
    assert!(
        ok && out.contains("README.md") && out.contains("Kwantowyxyz"),
        "{out}"
    );

    // samonauka z wiedzy wbudowanej
    let (ok, out, _) = run_bin(&["ask", "czym jest samonauka?"], &hist, None);
    assert!(ok && out.contains("nie trenuję modelu"), "{out}");

    // export/import + forget
    let export = dir.join("export.rdza");
    let (ok, _, err) = run_bin(&["learn", "export", export.to_str().unwrap()], &hist, None);
    assert!(ok, "{err}");
    let (ok, out, _) = run_bin(&["learn", "forget", "ulubiony kolor"], &hist, None);
    assert!(ok && out.contains("zapomniane"), "{out}");
    let (ok, _, err) = run_bin(&["learn", "import", export.to_str().unwrap()], &hist, None);
    assert!(ok, "{err}");
    let (ok, out, _) = run_bin(&["ask", "jaki jest ulubiony kolor?"], &hist, None);
    assert!(ok && out.contains("zielony"), "{out}");

    let (ok, out, _) = run_bin(&["--json", "learn", "stats"], &hist, None);
    assert!(ok && out.contains("\"weights\""), "{out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_buggy_app_red_then_fix_green_original_untouched() {
    let dir = temp_dir("buggy");
    let hist = dir.join("history.rdza");

    // Dry-run: czerwono przed, plan poprawek, bez zapisu.
    let (ok, out, err) = run_bin(&["test", "app", "buggy-rust"], &hist, None);
    assert!(!ok, "{out} {err}");
    assert!(out.contains("przed poprawką"), "{out}");
    assert!(out.contains("dry-run"), "{out}");

    // Pętla z --apply w kopii roboczej: zielono.
    let (ok, out, err) = run_bin(
        &["test", "fix", "app", "buggy-rust", "--apply"],
        &hist,
        None,
    );
    assert!(ok, "{out} {err}");
    assert!(out.contains("zielono"), "{out}");

    // Oryginał w repo dalej celowo zepsuty.
    let original =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-apps/buggy-rust/src/lib.rs");
    let text = std::fs::read_to_string(&original).unwrap();
    assert!(text.contains("tekstt"), "oryginał ma zostać zepsuty");

    // Samonauka zapisała epizody reguł.
    let (ok, out, _) = run_bin(&["learn", "stats"], &hist, None);
    assert!(ok && out.contains("epizody"), "{out}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_test_project_and_fix_json() {
    let dir = temp_dir("project");
    let hist = dir.join("history.rdza");
    let project = dir.join("proj");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"proj\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/lib.rs"),
        "pub fn f() -> i32 {\n    42\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(super::f(), 42);\n    }\n}\n",
    )
    .unwrap();

    let (ok, out, err) = run_bin(&["--json", "test", project.to_str().unwrap()], &hist, None);
    assert!(ok && out.contains("\"passed\":1"), "{out} {err}");

    let (ok, out, _) = run_bin(&["test", "report"], &hist, None);
    assert!(ok && out.contains("werdykt"), "{out}");

    let (ok, out, err) = run_bin(&["--json", "fix", project.to_str().unwrap()], &hist, None);
    assert!(ok && out.contains("\"applied\":false"), "{out} {err}");

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- ClamAV / auditd / Wazuh (fake narzędzia przez env)

fn run_bin_env(
    args: &[&str],
    history_path: &PathBuf,
    envs: &[(&str, &str)],
) -> (Option<i32>, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zlom-ai"));
    cmd.arg("--history-file")
        .arg(history_path)
        .args(args)
        .env_remove("ZLOM_AI_OLLAMA")
        .env_remove("ZLOM_AI_OLLAMA_MODEL")
        .env("SWAPSRV_AUTOSTART", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let out = cmd.output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn write_script(path: &PathBuf, body: &str) {
    std::fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn cli_clamav_fake_clean_infected_skip_quarantine() {
    let dir = temp_dir("clamav");
    let home = dir.join("home");
    let history = dir.join("history.rdza");
    let fake = dir.join("fake-clamscan");
    write_script(
        &fake,
        "#!/bin/sh\nfound=0\nfor a in \"$@\"; do\n  case \"$a\" in\n    *eicar*|*zly*) echo \"$a: Win.Test.EICAR_HDB-1 FOUND\"; found=1 ;;\n  esac\ndone\necho \"Scanned files: 2\"\nif [ \"$found\" = 1 ]; then echo \"Infected files: 1\"; exit 1; fi\necho \"Infected files: 0\"\nexit 0\n",
    );
    let project = dir.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("clean.txt"), "czysty\n").unwrap();
    let envs = [
        ("ZLOM_AI_HOME", home.to_str().unwrap()),
        ("ZLOM_AI_CLAMSCAN", fake.to_str().unwrap()),
    ];
    let (code, out, err) = run_bin_env(
        &["test", "clamav", project.to_str().unwrap()],
        &history,
        &envs,
    );
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("[OK] ClamAV"), "{out}");

    std::fs::write(project.join("zly.bin"), "zly\n").unwrap();
    let (code, out, _) = run_bin_env(
        &["clamav", project.to_str().unwrap(), "--json"],
        &history,
        &envs,
    );
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("\"verdict\":\"INFECTED\""), "{out}");
    // Dry scan niczego nie rusza.
    assert!(project.join("zly.bin").exists());

    let quarantine = dir.join("quarantine");
    let (code, out, _) = run_bin_env(
        &[
            "test",
            "clamav",
            project.to_str().unwrap(),
            "--quarantine",
            quarantine.to_str().unwrap(),
        ],
        &history,
        &envs,
    );
    assert_eq!(code, Some(1), "{out}");
    assert!(
        !project.join("zly.bin").exists(),
        "kwarantanna przenosi wykryte"
    );
    assert!(project.join("clean.txt").exists(), "czysty plik zostaje");
    assert!(quarantine.join("zly.bin").exists());
    let log = std::fs::read_to_string(quarantine.join("quarantine.log")).unwrap();
    assert!(log.contains("Win.Test.EICAR_HDB-1"), "{log}");

    // Brak clamscan = SKIP (kod 3, odróżnialny od infekcji).
    let missing = dir.join("nie-ma-clamscan");
    let (code, out, _) = run_bin_env(
        &["test", "clamav", project.to_str().unwrap(), "--json"],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_CLAMSCAN", missing.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(3), "{out}");
    assert!(out.contains("\"verdict\":\"SKIP\""), "{out}");
    assert!(out.contains("pkg install clamav"), "{out}");

    // Błąd clamscan (kod 2) = ERROR.
    let fake_err = dir.join("fake-clamscan-err");
    write_script(
        &fake_err,
        "#!/bin/sh\necho 'ERROR: database missing' >&2\nexit 2\n",
    );
    let (code, out, _) = run_bin_env(
        &["test", "clamav", project.to_str().unwrap()],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_CLAMSCAN", fake_err.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("[ERROR]"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_auditd_fake_ok_warn_skip_rules() {
    let dir = temp_dir("auditd");
    let home = dir.join("home");
    let history = dir.join("history.rdza");
    let fake_ctl = dir.join("fake-auditctl");
    let apply_log = dir.join("apply.log");
    write_script(
        &fake_ctl,
        "#!/bin/sh\ncase \"$1\" in\n  -s) echo \"enabled ${FAKE_AUDIT_ENABLED:-1}\"; echo \"pid 123\"; echo \"backlog 0\"; echo \"lost 0\" ;;\n  -l) echo \"No rules\" ;;\n  *) echo \"$@\" >> \"$FAKE_AUDIT_LOG\" ;;\nesac\nexit 0\n",
    );
    let fake_search = dir.join("fake-ausearch");
    write_script(&fake_search, "#!/bin/sh\nexit 1\n");
    let missing = dir.join("nie-ma");
    let base_envs = [
        ("ZLOM_AI_HOME", home.to_str().unwrap()),
        ("ZLOM_AI_AUDITCTL", fake_ctl.to_str().unwrap()),
        ("ZLOM_AI_AUSEARCH", fake_search.to_str().unwrap()),
        ("ZLOM_AI_AUREPORT", missing.to_str().unwrap()),
        ("FAKE_AUDIT_LOG", apply_log.to_str().unwrap()),
    ];
    let (code, out, err) = run_bin_env(&["test", "auditd"], &history, &base_envs);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("[OK] auditd"), "{out}");

    let mut warn_envs = base_envs.to_vec();
    warn_envs.push(("FAKE_AUDIT_ENABLED", "0"));
    let (code, out, _) = run_bin_env(&["auditd", "--json"], &history, &warn_envs);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("\"verdict\":\"WARN\""), "{out}");
    assert!(out.contains("enabled 0"), "{out}");

    // Brak narzędzi = SKIP.
    let (code, out, _) = run_bin_env(
        &["test", "auditd"],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_AUDITCTL", missing.to_str().unwrap()),
            ("ZLOM_AI_AUSEARCH", missing.to_str().unwrap()),
            ("ZLOM_AI_AUREPORT", missing.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(3), "{out}");
    assert!(out.contains("[SKIP]"), "{out}");
    assert!(out.contains("Termux"), "{out}");

    // Brak uprawnień = SKIP z jasnym komunikatem.
    let fake_denied = dir.join("fake-auditctl-denied");
    write_script(
        &fake_denied,
        "#!/bin/sh\necho 'Permission denied' >&2\nexit 1\n",
    );
    let (code, out, _) = run_bin_env(
        &["test", "auditd"],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_AUDITCTL", fake_denied.to_str().unwrap()),
            ("ZLOM_AI_AUSEARCH", missing.to_str().unwrap()),
            ("ZLOM_AI_AUREPORT", missing.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(3), "{out}");
    assert!(out.contains("[SKIP]"), "{out}");

    // rules dry-run nic nie zmienia; --apply backup + wywołania.
    let (code, out, _) = run_bin_env(&["test", "auditd", "rules"], &history, &base_envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("zlom-repo"), "{out}");
    assert!(!apply_log.exists(), "dry-run nie woła auditctl do zapisu");
    let (code, out, _) = run_bin_env(
        &["test", "auditd", "rules", "--apply"],
        &history,
        &base_envs,
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("backup"), "{out}");
    let applied = std::fs::read_to_string(&apply_log).unwrap();
    assert!(applied.contains("/etc/passwd"), "{applied}");
    assert!(home.join("audit-backups").is_dir());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_wazuh_fake_home_alerts_rules_skip() {
    let dir = temp_dir("wazuh");
    let home = dir.join("home");
    let history = dir.join("history.rdza");
    let wazuh_home = dir.join("ossec");
    std::fs::create_dir_all(wazuh_home.join("etc/rules")).unwrap();
    std::fs::create_dir_all(wazuh_home.join("logs/alerts")).unwrap();
    std::fs::create_dir_all(wazuh_home.join("bin")).unwrap();
    std::fs::write(
        wazuh_home.join("etc/ossec.conf"),
        "<ossec_config><client><server><address>https://user:haslo@manager.example:1514</address></server></client><syscheck></syscheck><sca></sca></ossec_config>",
    )
    .unwrap();
    std::fs::write(
        wazuh_home.join("etc/client.keys"),
        "001 agent SEKRET-KLUCZA\n",
    )
    .unwrap();
    std::fs::write(
        wazuh_home.join("logs/alerts/alerts.json"),
        "{\"rule\":{\"level\":12,\"id\":\"100100\",\"description\":\"ClamAV infection FOUND\",\"groups\":[\"clamav\"]},\"full_log\":\"/tmp/zly FOUND\"}\n{\"rule\":{\"level\":3,\"id\":\"550\",\"description\":\"Integrity checksum changed\",\"groups\":[\"syscheck\",\"fim\"]},\"syscheck\":{\"path\":\"/etc/passwd\"}}\n",
    )
    .unwrap();
    let fake_control = wazuh_home.join("bin/wazuh-control");
    write_script(
        &fake_control,
        "#!/bin/sh\necho 'wazuh-agentd is running...'\necho 'wazuh-execd is running...'\n",
    );
    let envs = [
        ("ZLOM_AI_HOME", home.to_str().unwrap()),
        ("ZLOM_AI_WAZUH_HOME", wazuh_home.to_str().unwrap()),
        ("ZLOM_AI_WAZUH_CONTROL", fake_control.to_str().unwrap()),
    ];
    let (code, out, err) = run_bin_env(&["test", "wazuh", "--json"], &history, &envs);
    assert_eq!(code, Some(2), "{out} {err}");
    assert!(out.contains("\"verdict\":\"CRITICAL\""), "{out}");
    assert!(out.contains("manager.example"), "{out}");
    assert!(
        !out.contains("SEKRET-KLUCZA"),
        "client.keys nieczytane: {out}"
    );
    assert!(!out.contains("haslo"), "sekret managera zredagowany: {out}");

    // rules dry-run nic nie zmienia.
    let local_rules = wazuh_home.join("etc/rules/local_rules.xml");
    let (code, out, _) = run_bin_env(&["test", "wazuh", "rules"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("100100"), "{out}");
    assert!(!local_rules.exists());
    // --apply: backup + dopisanie, drugi raz bez duplikatów.
    std::fs::write(&local_rules, "<group name=\"local,\">\n</group>\n").unwrap();
    let (code, out, _) = run_bin_env(&["wazuh", "rules", "--apply"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(home.join("wazuh-backups").is_dir());
    let rules_text = std::fs::read_to_string(&local_rules).unwrap();
    assert_eq!(rules_text.matches("zlom-ai-rules-v1").count(), 1);
    let (code, out, _) = run_bin_env(&["wazuh", "rules", "--apply"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("już obecne"), "{out}");
    let rules_text = std::fs::read_to_string(&local_rules).unwrap();
    assert_eq!(
        rules_text.matches("zlom-ai-rules-v1").count(),
        1,
        "bez duplikatów"
    );

    // Brak instalacji = SKIP (kod 4).
    let missing = dir.join("nie-ma-ossec");
    let (code, out, _) = run_bin_env(
        &["test", "wazuh"],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_WAZUH_HOME", missing.to_str().unwrap()),
            ("ZLOM_AI_WAZUH_CONTROL", missing.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(4), "{out}");
    assert!(out.contains("[SKIP]"), "{out}");
    assert!(out.contains("Termux"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_security_test_apps_smoke() {
    let dir = temp_dir("sec-apps");
    let home = dir.join("home");
    let history = dir.join("history.rdza");
    let missing = dir.join("nie-ma");
    // audit-smoke i wazuh-smoke parsują syntetyczne dane offline.
    for app in ["audit-smoke", "wazuh-smoke"] {
        let (code, out, err) = run_bin_env(
            &["test", "app", app],
            &history,
            &[
                ("ZLOM_AI_HOME", home.to_str().unwrap()),
                ("ZLOM_AI_AUDITCTL", missing.to_str().unwrap()),
                ("ZLOM_AI_AUSEARCH", missing.to_str().unwrap()),
                ("ZLOM_AI_AUREPORT", missing.to_str().unwrap()),
                ("ZLOM_AI_WAZUH_HOME", missing.to_str().unwrap()),
                ("ZLOM_AI_WAZUH_CONTROL", missing.to_str().unwrap()),
            ],
        );
        assert_eq!(code, Some(0), "{app}: {out} {err}");
    }
    // clamav-smoke bez clamscan = SKIP w kopii roboczej.
    let (code, out, _) = run_bin_env(
        &["test", "app", "clamav-smoke"],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_CLAMSCAN", missing.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("SKIP"), "{out}");
    // EICAR nie leży w repo, tylko w kopii roboczej.
    let repo_app = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-apps/clamav-smoke");
    assert!(!repo_app.join("eicar.com.txt").exists());
    // Z fake clamscan wykrywającym EICAR aplikacja przechodzi.
    let fake = dir.join("fake-clamscan");
    write_script(
        &fake,
        "#!/bin/sh\nfound=0\nfor a in \"$@\"; do case \"$a\" in *eicar*) echo \"$a: Win.Test.EICAR_HDB-1 FOUND\"; found=1;; esac; done\necho \"Scanned files: 3\"\nif [ \"$found\" = 1 ]; then echo \"Infected files: 1\"; exit 1; fi\nexit 0\n",
    );
    let (code, out, err) = run_bin_env(
        &["test", "app", "clamav-smoke"],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_CLAMSCAN", fake.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("EICAR wykryty: true"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_opendkim_fake_config_dns_skip_apply() {
    let dir = temp_dir("opendkim");
    let home = dir.join("home");
    let history = dir.join("history.rdza");
    let missing = dir.join("nie-ma");
    // Fake opendkim + testkey (testkey loguje wywołania).
    let fake = dir.join("fake-opendkim");
    write_script(&fake, "#!/bin/sh\necho 'OpenDKIM Filter v2.11.0'\n");
    let testkey_log = dir.join("testkey.log");
    let fake_testkey = dir.join("fake-opendkim-testkey");
    write_script(
        &fake_testkey,
        "#!/bin/sh\necho \"$@\" >> \"$FAKE_TESTKEY_LOG\"\necho 'key OK'\nexit 0\n",
    );
    // Config + tabele + klucz 0644 (WARN) w kopii.
    let etc = dir.join("etc");
    std::fs::create_dir_all(etc.join("keys")).unwrap();
    std::fs::write(
        etc.join("opendkim.conf"),
        "Mode v\nSocket local:/run/opendkim/opendkim.sock\nKeyTable refile:key.table\nSigningTable refile:signing.table\nTrustedHosts refile:trusted.hosts\n",
    )
    .unwrap();
    std::fs::write(
        etc.join("key.table"),
        "mail._domainkey.example.invalid example.invalid:mail:keys/mail.private\n",
    )
    .unwrap();
    std::fs::write(
        etc.join("signing.table"),
        "*@example.invalid mail._domainkey.example.invalid\n",
    )
    .unwrap();
    std::fs::write(etc.join("trusted.hosts"), "127.0.0.1\n").unwrap();
    let key = etc.join("keys/mail.private");
    std::fs::write(&key, "SEKRET-KLUCZA-DKIM\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let message = dir.join("wiadomosc.eml");
    std::fs::write(
        &message,
        "From: a@example.invalid\nDKIM-Signature: v=1; a=rsa-sha256; d=example.invalid; s=mail;\n bh=47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=;\n b=AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcd=\n\ntresc\n",
    )
    .unwrap();
    let envs = [
        ("ZLOM_AI_HOME", home.to_str().unwrap()),
        ("ZLOM_AI_OPENDKIM", fake.to_str().unwrap()),
        ("ZLOM_AI_OPENDKIM_TESTKEY", fake_testkey.to_str().unwrap()),
        ("FAKE_TESTKEY_LOG", testkey_log.to_str().unwrap()),
        ("ZLOM_AI_SYSTEMCTL", missing.to_str().unwrap()),
    ];
    let config = etc.join("opendkim.conf");
    // Bez --dns: WARN (Mode v + prawa klucza 0644), testkey NIE wołany.
    let (code, out, err) = run_bin_env(
        &[
            "test",
            "opendkim",
            "--config",
            config.to_str().unwrap(),
            "--message",
            message.to_str().unwrap(),
            "--json",
        ],
        &history,
        &envs,
    );
    assert_eq!(code, Some(1), "{out} {err}");
    assert!(out.contains("\"verdict\":\"WARN\""), "{out}");
    assert!(
        !out.contains("SEKRET-KLUCZA-DKIM"),
        "treść klucza nigdy w raporcie: {out}"
    );
    assert!(!testkey_log.exists(), "bez --dns testkey nie jest wołany");
    // Z --dns: testkey wołany raz, rekord OK.
    let (code, out, _) = run_bin_env(
        &[
            "opendkim",
            "--config",
            config.to_str().unwrap(),
            "--message",
            message.to_str().unwrap(),
            "--dns",
        ],
        &history,
        &envs,
    );
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("DNS (--dns): rekord selektora OK"), "{out}");
    let log = std::fs::read_to_string(&testkey_log).unwrap();
    assert!(log.contains("-d example.invalid -s mail"), "{log}");
    // Brak instalacji i configu = SKIP.
    let (code, out, _) = run_bin_env(
        &["test", "opendkim", "--config", missing.to_str().unwrap()],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_OPENDKIM", missing.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(3), "{out}");
    assert!(out.contains("[SKIP]"), "{out}");
    // config dry-run nic nie pisze; --apply backup + zapis.
    let target = dir.join("nowy-opendkim.conf");
    let (code, out, _) = run_bin_env(
        &[
            "test",
            "opendkim",
            "config",
            "--config",
            target.to_str().unwrap(),
        ],
        &history,
        &envs,
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("Mode sv"), "{out}");
    assert!(!target.exists(), "dry-run nic nie pisze");
    let (code, out, _) = run_bin_env(
        &[
            "test",
            "opendkim",
            "config",
            "--config",
            target.to_str().unwrap(),
            "--apply",
        ],
        &history,
        &envs,
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(target.exists());
    assert!(home.join("opendkim-backups").is_dir());
    assert!(out.contains("opendkim-genkey"), "{out}");
    // Aplikacja testowa offline.
    let (code, out, err) = run_bin_env(
        &["test", "app", "opendkim-smoke"],
        &history,
        &[
            ("ZLOM_AI_HOME", home.to_str().unwrap()),
            ("ZLOM_AI_OPENDKIM", missing.to_str().unwrap()),
        ],
    );
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("SKIP"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_audit_security_skip_trend_history_schedule_daemon() {
    let dir = temp_dir("audit");
    let home = dir.join("home");
    let history = dir.join("history.rdza");
    let missing = dir.join("nie-ma-takiego-narzedzia");
    let envs: Vec<(&str, &str)> = vec![
        ("ZLOM_AI_HOME", home.to_str().unwrap()),
        ("ZLOM_AI_CLAMSCAN", missing.to_str().unwrap()),
        ("ZLOM_AI_AUDITCTL", missing.to_str().unwrap()),
        ("ZLOM_AI_WAZUH_CONTROL", missing.to_str().unwrap()),
        ("ZLOM_AI_WAZUH_HOME", missing.to_str().unwrap()),
        ("ZLOM_AI_OPENDKIM", missing.to_str().unwrap()),
        ("ZLOM_AI_METH_BINARIES", "none"),
        ("ZLOM_AI_SYSTEMCTL", "none"),
    ];
    // Audyt bezpieczeństwa bez narzędzi: same SKIP, werdykt OK.
    let (code, out, err) = run_bin_env(&["audit", "security"], &history, &envs);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("[OK] audyt security"), "{out}");
    assert!(out.contains("5 SKIP"), "{out}");
    assert!(out.contains("pierwszy audyt"), "{out}");
    // Drugi audyt: trend bez zmian; alias audyt działa tak samo.
    let (code, out, _) = run_bin_env(&["audyt", "security", "--json"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("\"verdict\":\"OK\""), "{out}");
    assert!(out.contains("\"trend\":\"same\""), "{out}");
    assert!(out.contains("\"skipped\":5"), "{out}");
    // Historia i ostatni raport; pliki 0600.
    let (code, out, _) = run_bin_env(&["audit", "history"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("[OK]"), "{out}");
    let (code, out, _) = run_bin_env(&["audit", "report"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("verdict = \"OK\""), "{out}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let audits = home.join("audits");
        let mode = std::fs::metadata(&audits).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
    // Harmonogram: dry-run nic nie pisze.
    let (code, out, _) = run_bin_env(
        &[
            "audit",
            "schedule",
            "--every",
            "daily",
            "--modules",
            "security",
        ],
        &history,
        &envs,
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("dry-run"), "{out}");
    assert!(
        !home.join("schedule.rdza").exists(),
        "dry-run nic nie pisze"
    );
    // --apply na fake zlom: wpis cron zapisany.
    let fake_zlom = dir.join("fake-zlom");
    let zlom_log = dir.join("zlom-cron.log");
    write_script(
        &fake_zlom,
        &format!(
            "#!/bin/sh\necho \"$@\" >> {}\necho 'dodano zadanie zlom-ai-audit'\n",
            zlom_log.display()
        ),
    );
    let mut envs_apply = envs.clone();
    envs_apply.push(("ZLOM_AI_ZLOM", fake_zlom.to_str().unwrap()));
    let (code, out, err) = run_bin_env(
        &[
            "audit",
            "schedule",
            "--every",
            "6h",
            "--modules",
            "security",
            "--notify",
            "--apply",
        ],
        &history,
        &envs_apply,
    );
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("zlom-cron"), "{out}");
    let logged = std::fs::read_to_string(&zlom_log).unwrap();
    assert!(
        logged.contains("cron add --name zlom-ai-audit --every 6h"),
        "{logged}"
    );
    assert!(
        logged.contains("zlom-ai audit security --notify"),
        "{logged}"
    );
    let (code, out, _) = run_bin_env(&["audit", "schedule", "status"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("co 6h"), "{out}");
    // Daemon --once: audyt + aktualizacja stanu, bez powiadomienia przy OK.
    let notify_log = dir.join("notify.log");
    let fake_notify = dir.join("fake-notify");
    write_script(
        &fake_notify,
        &format!("#!/bin/sh\necho \"$@\" >> {}\n", notify_log.display()),
    );
    let mut envs_daemon = envs.clone();
    envs_daemon.push(("ZLOM_AI_NOTIFY_CMD", fake_notify.to_str().unwrap()));
    let (code, out, err) = run_bin_env(&["audit", "daemon", "--once"], &history, &envs_daemon);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(!notify_log.exists(), "bez spamu przy OK");
    // Pominięty bieg: cofnij next_run, daemon raportuje.
    let schedule_path = home.join("schedule.rdza");
    let text = std::fs::read_to_string(&schedule_path).unwrap();
    let past = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 13 * 3600;
    let text = text
        .lines()
        .map(|l| {
            if l.starts_with("next_run") {
                format!("next_run = {past}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&schedule_path, text).unwrap();
    let (code, out, _) = run_bin_env(&["audit", "daemon", "--once"], &history, &envs_daemon);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("pominięte biegi"), "{out}");
    // Lock drugiej instancji: żywy pid w locku blokuje daemon.
    std::fs::write(
        home.join("audit-daemon.lock"),
        format!("{}\n", std::process::id()),
    )
    .unwrap();
    let (code, _, err) = run_bin_env(&["audit", "daemon", "--once"], &history, &envs_daemon);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("już działa"), "{err}");
    std::fs::remove_file(home.join("audit-daemon.lock")).unwrap();
    // Powiadomienie przy infekcji (fake clamscan FOUND).
    let fake_clam = dir.join("fake-clamscan-infected");
    write_script(
        &fake_clam,
        "#!/bin/sh\necho \"plik: Win.Test.EICAR_HDB-1 FOUND\"\necho \"Scanned files: 1\"\necho \"Infected files: 1\"\nexit 1\n",
    );
    let mut envs_infected = envs_daemon.clone();
    envs_infected.retain(|(k, _)| *k != "ZLOM_AI_CLAMSCAN");
    envs_infected.push(("ZLOM_AI_CLAMSCAN", fake_clam.to_str().unwrap()));
    let (code, out, err) = run_bin_env(
        &["audit", "daemon", "--once", "--notify"],
        &history,
        &envs_infected,
    );
    assert_eq!(code, Some(3), "{out} {err}");
    assert!(out.contains("CRITICAL"), "{out}");
    assert!(notify_log.exists(), "powiadomienie przy porażce");
    // Wyłączenie harmonogramu.
    let (code, out, _) = run_bin_env(&["audit", "schedule", "off"], &history, &envs_apply);
    assert_eq!(code, Some(0), "{out}");
    let (code, out, _) = run_bin_env(&["audit", "schedule", "status"], &history, &envs);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("WYŁĄCZONY"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_swapsrv_autostart_fake_server_idempotent_index() {
    // Fake swapsrv (python): /health i /index, log startów.
    let dir = temp_dir("swapsrv-autostart");
    let home = dir.join("home");
    let swapsrv_home = dir.join("swapsrv-home");
    let history = dir.join("history.rdza");
    let spawn_log = dir.join("spawns.log");
    let fake = dir.join("fake-swapsrv");
    write_script(
        &fake,
        &format!(
            r#"#!/usr/bin/env python3
import sys, os
from http.server import BaseHTTPRequestHandler, HTTPServer
bind = "127.0.0.1:7421"
args = sys.argv[1:]
for i, a in enumerate(args):
    if a == "--bind" and i + 1 < len(args):
        bind = args[i + 1]
host, port = bind.rsplit(":", 1)
with open({log:?}, "a") as f:
    f.write("start\n")
class H(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/health":
            body = b'{{"server":"swapsrv","status":"ok","version":"0.2.0","bind":"' + bind.encode() + b'","index_programs":2}}'
        elif self.path == "/index":
            body = b'{{"server":"swapsrv-index","programs":[{{"name":"zlom"}},{{"name":"zlom-ai"}}],"wrappers":[],"modules":[]}}'
        else:
            self.send_response(404); self.end_headers(); return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass
HTTPServer((host, int(port)), H).serve_forever()
"#,
            log = spawn_log.to_string_lossy()
        ),
    );
    // Wolny port.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}");
    let envs: Vec<(&str, &str)> = vec![
        ("ZLOM_AI_HOME", home.to_str().unwrap()),
        ("SWAPSRV_AUTOSTART", "1"),
        ("SWAPSRV_BIN", fake.to_str().unwrap()),
        ("SWAPSRV_HOME", swapsrv_home.to_str().unwrap()),
        ("SWAPSRV_URL", url.as_str()),
    ];
    // Start programu autostartuje serwer.
    let (code, out, err) = run_bin_env(&["ask", "czym", "jest", "RDZA?"], &history, &envs);
    assert_eq!(code, Some(0), "{out} {err}");
    // Drugi start: serwer już działa, bez drugiego spawna.
    let (code, out, err) = run_bin_env(&["doctor"], &history, &envs);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("swapsrv"), "{out}");
    assert!(out.contains("index 2 programów"), "{out}");
    let spawns = std::fs::read_to_string(&spawn_log).unwrap();
    assert_eq!(spawns.lines().count(), 1, "jeden daemon: {spawns}");
    assert!(swapsrv_home.join("swapsrv.pid").exists());
    // Stop własnego daemona z pidfile (cmdline zawiera fake-swapsrv?
    // weryfikacja wymaga 'swapsrv serve' — ścieżka fake ma swapsrv,
    // argument serve też jest w cmdline).
    let pid_text = std::fs::read_to_string(swapsrv_home.join("swapsrv.pid")).unwrap();
    let pid: u32 = pid_text
        .lines()
        .find_map(|l| l.strip_prefix("pid = "))
        .and_then(|v| v.trim().parse().ok())
        .unwrap();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_meth_synthetic_json_and_app() {
    let dir = temp_dir("meth");
    let home = dir.join("home");
    let history = dir.join("history.rdza");
    let file = dir.join("synthetic");
    std::fs::write(&file, zlom_ai::meth::synthetic_elf()).unwrap();
    let missing_rdza = dir.join("nie-ma-rdzy");
    let envs: Vec<(&str, &str)> = vec![
        ("ZLOM_AI_HOME", home.to_str().unwrap()),
        ("ZLOM_AI_RDZA", missing_rdza.to_str().unwrap()),
    ];
    // Syntetyczny ELF: WARN za .symtab, kod wyjścia 1.
    let (code, out, err) = run_bin_env(&["test", "meth", file.to_str().unwrap()], &history, &envs);
    assert_eq!(code, Some(1), "{out} {err}");
    assert!(out.contains("[WARN] meth"), "{out}");
    assert!(out.contains(".symtab"), "{out}");
    assert!(out.contains("wbudowany parser"), "{out}");
    assert!(home.join("tests/meth-hashes.rdza").is_file());
    // JSON + alias meth.
    let (code, out, _) = run_bin_env(&["meth", file.to_str().unwrap(), "--json"], &history, &envs);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("\"verdict\":\"WARN\""), "{out}");
    assert!(out.contains("\"type\":\"ELF\""), "{out}");
    // Aplikacja testowa meth-smoke.
    let (code, out, err) = run_bin_env(&["test", "app", "meth-smoke"], &history, &envs);
    assert_eq!(code, Some(0), "{out} {err}");
    assert!(out.contains("meth-smoke"), "{out}");
}
