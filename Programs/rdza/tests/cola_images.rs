//! E2E: cola img/iso build+verify, rdza install .img/.iso.
use std::{fs, process::Command};

#[test]
fn cola_img_iso_and_rdza_install() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    fs::create_dir_all(src.join("EFI/BOOT")).unwrap();
    fs::write(src.join("README.txt"), b"witaj\n").unwrap();
    fs::write(src.join("EFI/BOOT/BOOTX64.EFI"), b"MZboot").unwrap();
    let cola = env!("CARGO_BIN_EXE_cola");
    let rdza = env!("CARGO_BIN_EXE_rdza");
    let img = dir.path().join("test.img");
    let iso = dir.path().join("test.iso");
    for args in [
        vec![
            "img",
            "build",
            src.to_str().unwrap(),
            "-o",
            img.to_str().unwrap(),
            "--fs",
            "fat16",
            "--size",
            "16M",
        ],
        vec!["img", "verify", img.to_str().unwrap()],
        vec![
            "iso",
            "build",
            src.to_str().unwrap(),
            "-o",
            iso.to_str().unwrap(),
            "--bootable",
        ],
        vec!["iso", "verify", iso.to_str().unwrap()],
        vec!["iso", "info", iso.to_str().unwrap()],
    ] {
        let out = Command::new(cola).args(&args).output().unwrap();
        assert!(
            out.status.success(),
            "cola {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(dir.path().join("test.img.sha256").exists());
    assert!(dir.path().join("test.iso.sha256").exists());
    let home = dir.path().join("rdza-home");
    for image in [&img, &iso] {
        let out = Command::new(rdza)
            .args(["install", "-y", image.to_str().unwrap()])
            .env("RDZA_HOME", &home)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "rdza install {}: {}",
            image.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(home.join("packages/test/0.0.0/README.txt").exists());
}
