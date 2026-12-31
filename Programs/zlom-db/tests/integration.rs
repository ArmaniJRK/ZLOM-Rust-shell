use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;
use zlom_db::{Db, Store};

fn temp_db(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "zlom-db-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("db.rdza")
}

fn fields(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn crud_namespaces_tables_config_services() {
    let path = temp_db("crud");
    let store = Store::new(path.clone());
    store
        .update(|db| {
            db.set("default", "kolor", "zielony")?;
            db.set("aplikacja", "kolor", "niebieski")?; // izolacja przestrzeni
            db.table_insert(
                "default",
                "uzytkownicy",
                "armani",
                fields(&[("rola", "root"), ("miasto", "Rypin")]),
            )?;
            db.config_set(None, "motyw", "ciemny")?;
            db.config_set(Some("aplikacja"), "motyw", "jasny")?;
            db.service_register("swapsrv", "127.0.0.1:7421", "serwer modułów")?;
            Ok(())
        })
        .unwrap();

    let db = store.load().unwrap();
    assert_eq!(db.get("default", "kolor").as_deref(), Some("zielony"));
    assert_eq!(db.get("aplikacja", "kolor").as_deref(), Some("niebieski"));
    assert_eq!(db.list("default", Some("kol")).len(), 1);
    assert!(db
        .search("default", "RYpin")
        .iter()
        .any(|h| h.contains("armani")));
    let rec = db.table_get("default", "uzytkownicy", "armani").unwrap();
    assert_eq!(rec.fields["rola"], "root");
    assert_eq!(db.table_search("default", "uzytkownicy", "root").len(), 1);
    assert_eq!(db.config_get(None, "motyw").as_deref(), Some("ciemny"));
    assert_eq!(
        db.config_get(Some("aplikacja"), "motyw").as_deref(),
        Some("jasny")
    );
    assert_eq!(db.service_get("swapsrv").unwrap().address, "127.0.0.1:7421");
    assert!(!db.history.is_empty());

    store
        .update(|db| {
            assert!(db.delete("default", "kolor")?);
            assert!(db.table_delete("default", "uzytkownicy", "armani")?);
            assert!(db.service_remove("swapsrv")?);
            Ok(())
        })
        .unwrap();
    let db = store.load().unwrap();
    assert!(db.get("default", "kolor").is_none());
    assert!(db.table_list("default", "uzytkownicy").is_empty());
    assert!(db.service_list().is_empty());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn transaction_rollback_and_atomic_permissions() {
    let path = temp_db("tx");
    let store = Store::new(path.clone());
    store
        .update(|db| db.set("default", "a", "1").map(|_| ()))
        .unwrap();
    // Błąd w transakcji = rollback, plik nietknięty.
    let before = std::fs::read_to_string(&path).unwrap();
    let err = store.update(|db| {
        db.set("default", "a", "2")?;
        Err::<(), String>("celowy błąd".into())
    });
    assert!(err.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    assert_eq!(
        store.load().unwrap().get("default", "a").as_deref(),
        Some("1")
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "plik bazy ma mieć 0600");
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn locking_blocks_second_writer() {
    let path = temp_db("lock");
    let mut store = Store::new(path.clone());
    store.lock_timeout = Duration::from_millis(100);
    let _lock = zlom_db::FileLock::acquire(&path, Duration::from_secs(1)).unwrap();
    assert!(store
        .update(|db| db.set("default", "x", "y").map(|_| ()))
        .is_err());
    drop(_lock);
    store
        .update(|db| db.set("default", "x", "y").map(|_| ()))
        .unwrap();
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn export_import_merge_replace_backup() {
    let path = temp_db("io");
    let store = Store::new(path.clone());
    store
        .update(|db| {
            db.set("default", "a", "1")?;
            db.set("default", "b", "2")?;
            Ok(())
        })
        .unwrap();
    let backup = store.backup(None).unwrap();
    assert!(backup.exists());
    let exported = Db::from_json(&std::fs::read_to_string(&backup).unwrap()).unwrap();
    assert_eq!(exported.get("default", "b").as_deref(), Some("2"));

    // Scalenie: import wygrywa przy konflikcie, reszta zostaje.
    let mut other = Db::default();
    other.set("default", "a", "9").unwrap();
    other.set("inna", "c", "3").unwrap();
    store
        .update(|db| {
            db.import(other, false);
            Ok(())
        })
        .unwrap();
    let db = store.load().unwrap();
    assert_eq!(db.get("default", "a").as_deref(), Some("9"));
    assert_eq!(db.get("default", "b").as_deref(), Some("2"));
    assert_eq!(db.get("inna", "c").as_deref(), Some("3"));

    // Podmiana: stara zawartość znika.
    store
        .update(|db| {
            db.import(exported, true);
            Ok(())
        })
        .unwrap();
    let db = store.load().unwrap();
    assert_eq!(db.get("default", "a").as_deref(), Some("1"));
    assert!(db.get("inna", "c").is_none());

    // Uszkodzony plik = czytelny błąd, nie panika.
    std::fs::write(&path, "{to nie json").unwrap();
    assert!(store.load().is_err());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn validation_rejects_bad_names() {
    let mut db = Db::default();
    assert!(db.set("../ucieczka", "k", "v").is_err());
    assert!(db.create_namespace("a/b").is_err());
    assert!(db.delete_namespace("default").is_err());
    assert!(db.service_register("zła/nazwa", "127.0.0.1:1", "").is_err());
    assert!(Db::from_json(r#"{"format":"obcy"}"#).is_err());
}

fn cli(db: &PathBuf, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_zlom-db"))
        .arg("--db")
        .arg(db)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn cli_crud_json_tx_and_mould() {
    let path = temp_db("cli");
    let (ok, out, _) = cli(&path, &["--version"]);
    assert!(ok && out.contains("zlom-db"), "{out}");
    let (ok, out, _) = cli(&path, &["-h"]);
    assert!(ok && out.contains("table insert"), "{out}");

    assert!(cli(&path, &["set", "klucz", "wartość", "z", "spacjami"]).0);
    let (ok, out, _) = cli(&path, &["--json", "get", "klucz"]);
    assert!(
        ok && out.contains("\"ok\":true") && out.contains("wartość z spacjami"),
        "{out}"
    );
    assert!(cli(&path, &["--ns", "app", "set", "klucz", "inna"]).0);
    let (_, out, _) = cli(&path, &["get", "klucz"]);
    assert!(out.contains("wartość"), "{out}");

    assert!(cli(&path, &["table", "insert", "osoby", "1", "imie=Armani"]).0);
    let (_, out, _) = cli(&path, &["table", "search", "osoby", "armani"]);
    assert!(out.contains("imie=Armani"), "{out}");
    assert!(cli(&path, &["config", "set", "motyw", "ciemny"]).0);
    assert!(cli(&path, &["service", "register", "swapsrv", "127.0.0.1:7421"]).0);
    let (_, out, _) = cli(&path, &["--json", "service", "list"]);
    assert!(out.contains("swapsrv"), "{out}");
    let (_, out, _) = cli(&path, &["history", "5"]);
    assert!(out.contains("service.register"), "{out}");

    // tx: zła linia wycofuje całość
    let txfile = path.parent().unwrap().join("tx.txt");
    std::fs::write(&txfile, "set tx1 ok\nzla operacja tutaj\n").unwrap();
    assert!(!cli(&path, &["tx", txfile.to_str().unwrap()]).0);
    assert!(!cli(&path, &["get", "tx1"]).0);
    std::fs::write(&txfile, "set tx1 ok\nconfig set jezyk pl\n").unwrap();
    assert!(cli(&path, &["tx", txfile.to_str().unwrap()]).0);
    assert!(cli(&path, &["get", "tx1"]).1.contains("ok"));

    // export/import przez CLI
    let export = path.parent().unwrap().join("export.json");
    assert!(cli(&path, &["export", export.to_str().unwrap()]).0);
    assert!(cli(&path, &["delete", "klucz"]).0);
    assert!(cli(&path, &["restore", export.to_str().unwrap()]).0);
    assert!(cli(&path, &["get", "klucz"]).0);
    let (ok, out, _) = cli(&path, &["backup"]);
    assert!(ok && out.contains("backup-"), "{out}");

    // rdzeń MOULD
    let mould_file = path.parent().unwrap().join("app.mould");
    std::fs::write(
        &mould_file,
        "manifest {\n    name = \"app\"\n}\nfn main[] {\n    print[42];\n}\n",
    )
    .unwrap();
    let (ok, out, err) = cli(&path, &["mould", "check", mould_file.to_str().unwrap()]);
    assert!(ok && out.contains("ok"), "{out} {err}");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
