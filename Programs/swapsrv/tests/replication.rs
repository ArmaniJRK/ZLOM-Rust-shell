//! Replikacja pull/push między serwerami + limity per użytkownik.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use swapsrv::replication::{replicate_pull, replicate_push, replicate_sync, SyncOptions};
use swapsrv::{request, request_ext, serve_on, sha256, Config, Limits, UserAccount};

fn start(cfg: Config) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || serve_on(listener, cfg));
    format!("http://{addr}")
}

fn temp_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("swapsrv-repl-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn seed(root: &Path, name: &str, version: &str, file: &str, data: &[u8]) {
    let dir = root.join(name).join(version);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(file), data).unwrap();
}

// pliki .rdza to kind rdza-package: treść musi być poprawnym .rdza
const WITAJ: &[u8] = b"module {\n    name = \"witaj\"\n}\n";
const WITAJ2: &[u8] = b"module {\n    name = \"witaj2\"\n}\n";
const INNY: &[u8] = b"module {\n    name = \"inny\"\n}\n";
const LOKALNY: &[u8] = b"module {\n    name = \"lokalny\"\n}\n";
const ZDALNY: &[u8] = b"module {\n    name = \"zdalny\"\n}\n";

fn user(name: &str, token: &str, upload: bool, limits: Limits) -> UserAccount {
    UserAccount {
        name: name.into(),
        token: token.into(),
        upload,
        limits,
    }
}

#[test]
fn pull_syncs_then_skips_conflict_and_force() {
    let remote_root = temp_root("pull-remote");
    seed(&remote_root, "witaj", "1.0.0", "witaj.rdza", WITAJ);
    seed(
        &remote_root,
        "witaj",
        "1.0.0",
        "libwitaj.rlib",
        b"!<arch>\ncode",
    );
    seed(&remote_root, "inny", "2.0.0", "inny.rdza", INNY);
    let server = start(Config {
        root: remote_root.clone(),
        users: vec![user(
            "alice",
            "token-alice-123456",
            false,
            Limits::default(),
        )],
        ..Config::default()
    });
    let local = temp_root("pull-local");
    let opts = SyncOptions::default();

    // zły token: manifest odrzucony
    assert!(replicate_pull(&local, &server, Some("zly"), &opts).is_err());
    assert!(replicate_pull(&local, &server, None, &opts).is_err());

    // dry-run nic nie zapisuje
    let dry = replicate_pull(
        &local,
        &server,
        Some("token-alice-123456"),
        &SyncOptions {
            dry_run: true,
            ..opts.clone()
        },
    )
    .unwrap();
    assert_eq!(dry.downloaded, 3);
    assert!(!local.join("witaj").exists());

    // właściwy pull: artefakty + metadata, checksum zgodny
    let report = replicate_pull(&local, &server, Some("token-alice-123456"), &opts).unwrap();
    assert!(report.is_clean(), "{}", report.summary());
    assert_eq!(report.downloaded, 3);
    assert_eq!(
        fs::read(local.join("witaj/1.0.0/witaj.rdza")).unwrap(),
        WITAJ
    );
    assert_eq!(
        fs::read(local.join("witaj/1.0.0/libwitaj.rlib")).unwrap(),
        b"!<arch>\ncode"
    );
    let meta = fs::read_to_string(local.join("witaj/1.0.0/meta/libwitaj.rlib.rdza")).unwrap();
    assert!(meta.contains("kind = \"rlib\""), "{meta}");

    // drugi pull: wszystko identyczne
    let report = replicate_pull(&local, &server, Some("token-alice-123456"), &opts).unwrap();
    assert_eq!((report.downloaded, report.skipped), (0, 3));

    // lokalna zmiana: konflikt bez --force, nadpisanie z --force
    fs::write(local.join("inny/2.0.0/inny.rdza"), WITAJ2).unwrap();
    let report = replicate_pull(&local, &server, Some("token-alice-123456"), &opts).unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(
        fs::read(local.join("inny/2.0.0/inny.rdza")).unwrap(),
        WITAJ2
    );
    let report = replicate_pull(
        &local,
        &server,
        Some("token-alice-123456"),
        &SyncOptions {
            force: true,
            ..opts.clone()
        },
    )
    .unwrap();
    assert_eq!(report.downloaded, 1);
    assert_eq!(fs::read(local.join("inny/2.0.0/inny.rdza")).unwrap(), INNY);

    // filtr po nazwie modułu
    let fresh = temp_root("pull-filter");
    let report = replicate_pull(
        &fresh,
        &server,
        Some("token-alice-123456"),
        &SyncOptions {
            only_name: Some("inny".into()),
            ..opts
        },
    )
    .unwrap();
    assert_eq!(report.downloaded, 1);
    assert!(!fresh.join("witaj").exists());
    let _ = fs::remove_dir_all(remote_root);
    let _ = fs::remove_dir_all(local);
    let _ = fs::remove_dir_all(fresh);
}

#[test]
fn push_syncs_skips_conflict_force_and_permission() {
    let local = temp_root("push-local");
    seed(&local, "witaj", "1.0.0", "witaj.rdza", WITAJ);
    seed(&local, "witaj", "1.0.0", "libwitaj.so", b"\x7fELF\x02fake");
    let remote_root = temp_root("push-remote");
    let server = start(Config {
        root: remote_root.clone(),
        upload: true,
        users: vec![
            user("bob", "token-bob-1234567", true, Limits::default()),
            user("eve", "token-eve-1234567", false, Limits::default()),
        ],
        ..Config::default()
    });
    let opts = SyncOptions::default();

    // użytkownik bez prawa publikacji: każdy artefakt odrzucony 403
    let report = replicate_push(&local, &server, Some("token-eve-1234567"), &opts).unwrap();
    assert_eq!(report.uploaded, 0);
    assert_eq!(report.failed.len(), 2, "{}", report.summary());
    assert!(report.failed[0].contains("403"), "{}", report.summary());

    // push z prawem: nazwy plików zachowane dokładnie (bez .rdza dla .so)
    let report = replicate_push(&local, &server, Some("token-bob-1234567"), &opts).unwrap();
    assert!(report.is_clean(), "{}", report.summary());
    assert_eq!(report.uploaded, 2);
    assert_eq!(
        fs::read(remote_root.join("witaj/1.0.0/libwitaj.so")).unwrap(),
        b"\x7fELF\x02fake"
    );
    // owner w metadata zdalnego serwera = użytkownik publikujący
    let meta = fs::read_to_string(remote_root.join("witaj/1.0.0/meta/witaj.rdza.rdza")).unwrap();
    assert!(meta.contains("owner = \"bob\""), "{meta}");
    assert_eq!(
        swapsrv::owned_bytes(&remote_root, "bob"),
        (WITAJ.len() + 9) as u64
    );

    // drugi push: identyczne pominięte
    let report = replicate_push(&local, &server, Some("token-bob-1234567"), &opts).unwrap();
    assert_eq!((report.uploaded, report.skipped), (0, 2));

    // lokalna zmiana: konflikt, potem --force
    fs::write(local.join("witaj/1.0.0/witaj.rdza"), WITAJ2).unwrap();
    let report = replicate_push(&local, &server, Some("token-bob-1234567"), &opts).unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(
        fs::read(remote_root.join("witaj/1.0.0/witaj.rdza")).unwrap(),
        WITAJ
    );
    let report = replicate_push(
        &local,
        &server,
        Some("token-bob-1234567"),
        &SyncOptions {
            force: true,
            ..opts
        },
    )
    .unwrap();
    assert_eq!(report.uploaded, 1);
    assert_eq!(
        fs::read(remote_root.join("witaj/1.0.0/witaj.rdza")).unwrap(),
        WITAJ2
    );
    let _ = fs::remove_dir_all(local);
    let _ = fs::remove_dir_all(remote_root);
}

#[test]
fn sync_bidirectional_merges_both_sides() {
    let local = temp_root("sync-local");
    seed(&local, "lokalny", "1.0.0", "lokalny.rdza", LOKALNY);
    let remote_root = temp_root("sync-remote");
    seed(&remote_root, "zdalny", "1.0.0", "zdalny.rdza", ZDALNY);
    let server = start(Config {
        root: remote_root.clone(),
        upload: true,
        token: Some("token-wspolny-123456".into()),
        ..Config::default()
    });
    let report = replicate_sync(
        &local,
        &server,
        Some("token-wspolny-123456"),
        &SyncOptions::default(),
    )
    .unwrap();
    assert!(report.is_clean(), "{}", report.summary());
    assert_eq!((report.downloaded, report.uploaded), (1, 1));
    assert!(local.join("zdalny/1.0.0/zdalny.rdza").exists());
    assert!(remote_root.join("lokalny/1.0.0/lokalny.rdza").exists());
    let _ = fs::remove_dir_all(local);
    let _ = fs::remove_dir_all(remote_root);
}

#[test]
fn per_user_rate_size_quota_transfer_limits() {
    let root = temp_root("limits");
    seed(&root, "przyklad", "0.1.0", "przyklad.rdza", b"czesc modulu");
    let server = start(Config {
        root: root.clone(),
        upload: true,
        users: vec![
            user(
                "alice",
                "token-alice-123456",
                true,
                Limits {
                    rate_per_minute: Some(3),
                    ..Limits::default()
                },
            ),
            user(
                "bob",
                "token-bob-1234567",
                true,
                Limits {
                    max_artifact_bytes: Some(8),
                    quota_bytes: Some(10),
                    ..Limits::default()
                },
            ),
            user(
                "carol",
                "token-carol-12345",
                false,
                Limits {
                    transfer_bytes_per_minute: Some(5),
                    max_artifact_bytes: Some(4),
                    ..Limits::default()
                },
            ),
        ],
        ..Config::default()
    });

    // rate: alice 3 zapytania OK, czwarte 429 z Retry-After; bob bez wpływu
    for _ in 0..3 {
        assert_eq!(
            request(&server, "GET", "/", Some("token-alice-123456"), &[])
                .unwrap()
                .status,
            200
        );
    }
    let r = request(&server, "GET", "/", Some("token-alice-123456"), &[]).unwrap();
    assert_eq!(r.status, 429);
    assert!(r.header("Retry-After").is_some());
    assert_eq!(
        request(&server, "GET", "/", Some("token-bob-1234567"), &[])
            .unwrap()
            .status,
        200
    );

    // max_artifact_bytes przy PUT: 9 B > 8 B -> 413
    let big = b"123456789";
    let r = request_ext(
        &server,
        "PUT",
        "/module/m/1.0.0/m.rdza",
        Some("token-bob-1234567"),
        big,
        &[
            ("X-Sha256", sha256::sha256_hex(big)),
            ("X-Keep-Extension", "1".into()),
        ],
    )
    .unwrap();
    assert_eq!(r.status, 413, "{}", String::from_utf8_lossy(&r.body));

    // quota: 8 B OK, kolejne 8 B przekracza 10 B -> 507;
    // --force tego samego pliku nie podwaja zużycia
    let eight = b"12345678";
    let put = |file: &str, data: &[u8], force: bool| {
        let mut h = vec![
            ("X-Sha256", sha256::sha256_hex(data)),
            ("X-Keep-Extension", "1".into()),
        ];
        if force {
            h.push(("X-Force", "1".into()));
        }
        request_ext(
            &server,
            "PUT",
            &format!("/module/m/1.0.0/{file}"),
            Some("token-bob-1234567"),
            data,
            &h,
        )
        .unwrap()
    };
    assert_eq!(put("a.txt", eight, false).status, 201);
    assert_eq!(put("b.txt", eight, false).status, 507);
    assert_eq!(put("a.txt", eight, true).status, 201);
    assert_eq!(swapsrv::owned_bytes(&root, "bob"), 8);

    // carol: artefakt 12 B > max 4 B -> 413 przy pobraniu
    let r = request(
        &server,
        "GET",
        "/module/przyklad/0.1.0",
        Some("token-carol-12345"),
        &[],
    )
    .unwrap();
    assert_eq!(r.status, 413);
    // transfer: pobranie 8 B > 5 B/min -> 429 (osobny użytkownik bez max)
    let server2_root = temp_root("limits2");
    seed(&server2_root, "x", "1.0.0", "x.rdza", b"12345678");
    let server2 = start(Config {
        root: server2_root.clone(),
        users: vec![user(
            "dave",
            "token-dave-123456",
            false,
            Limits {
                transfer_bytes_per_minute: Some(5),
                ..Limits::default()
            },
        )],
        ..Config::default()
    });
    let r = request(
        &server2,
        "GET",
        "/module/x/1.0.0",
        Some("token-dave-123456"),
        &[],
    )
    .unwrap();
    assert_eq!(r.status, 429);
    assert!(r.header("Retry-After").is_some());
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(server2_root);
}

#[test]
fn config_users_limits_replication_parse() {
    let cfg = Config::from_rdza(
        "server {\n    bind = \"127.0.0.1:7421\"\n    upload = true\n    replication = false\n}\n\
         limits {\n    rate_per_minute = 120\n    quota_bytes = 1000000\n}\n\
         user {\n    name = \"alice\"\n    token = \"token-alice-123456\"\n    upload = true\n    rate_per_minute = 10\n    max_artifact_bytes = 4096\n}\n\
         user {\n    name = \"bob\"\n    token = \"token-bob-1234567\"\n}\n",
    )
    .unwrap();
    assert!(!cfg.replication);
    assert_eq!(cfg.limits.rate_per_minute, Some(120));
    assert_eq!(cfg.users.len(), 2);
    assert!(cfg.users[0].upload);
    assert_eq!(cfg.users[0].limits.rate_per_minute, Some(10));
    assert_eq!(cfg.users[0].limits.max_artifact_bytes, Some(4096));
    // bob: domyślnie bez prawa publikacji
    assert!(!cfg.users[1].upload);
    // duplikaty i braki odrzucane
    assert!(Config::from_rdza(
        "user {\n name = \"a\"\n token = \"t1\"\n}\nuser {\n name = \"a\"\n token = \"t2\"\n}\n"
    )
    .is_err());
    assert!(Config::from_rdza(
        "user {\n name = \"a\"\n token = \"t1\"\n}\nuser {\n name = \"b\"\n token = \"t1\"\n}\n"
    )
    .is_err());
    assert!(Config::from_rdza("user {\n name = \"a\"\n}\n").is_err());
    assert!(Config::from_rdza("limits {\n rate_per_minute = -5\n}\n").is_err());
}

#[test]
fn manifest_endpoint_auth_and_disabled() {
    let root = temp_root("manifest");
    seed(&root, "witaj", "1.0.0", "witaj.rdza", WITAJ);
    let server = start(Config {
        root: root.clone(),
        token: Some("token-wspolny-123456".into()),
        ..Config::default()
    });
    assert_eq!(
        request(&server, "GET", "/replication/manifest", None, &[])
            .unwrap()
            .status,
        401
    );
    let r = request(
        &server,
        "GET",
        "/replication/manifest",
        Some("token-wspolny-123456"),
        &[],
    )
    .unwrap();
    assert_eq!(r.status, 200);
    let text = String::from_utf8_lossy(&r.body).into_owned();
    assert!(text.contains("name = \"witaj\""), "{text}");
    assert!(text.contains(&sha256::sha256_hex(WITAJ)), "{text}");
    // dokładny plik też działa
    let r = request(
        &server,
        "GET",
        "/module/witaj/1.0.0/witaj.rdza",
        Some("token-wspolny-123456"),
        &[],
    )
    .unwrap();
    assert_eq!(r.body, WITAJ);

    let server_off = start(Config {
        root: root.clone(),
        replication: false,
        ..Config::default()
    });
    assert_eq!(
        request(&server_off, "GET", "/replication/manifest", None, &[])
            .unwrap()
            .status,
        403
    );
    let _ = fs::remove_dir_all(root);
}
