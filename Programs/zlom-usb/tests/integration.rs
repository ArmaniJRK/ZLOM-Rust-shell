use std::path::{Path, PathBuf};
use std::process::Command;
use zlom_usb::{
    find_device, merge_lsusb, plan_eject, plan_format, plan_modeswitch, plan_mount, scan,
    ModeswitchOpts, Roots,
};

fn fake_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "zlom-usb-test-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let w = |rel: &str, content: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    };
    // pendrive SanDisk z partycją sdb1
    for (k, v) in [
        ("idVendor", "0781"),
        ("idProduct", "5567"),
        ("manufacturer", "SanDisk"),
        ("product", "Cruzer Blade"),
        ("serial", "ABC123"),
        ("bDeviceClass", "00"),
        ("speed", "480"),
        ("busnum", "1"),
        ("devnum", "3"),
        ("version", "2.00"),
        ("bMaxPower", "200mA"),
        ("authorized", "1"),
    ] {
        w(&format!("usb/1-2/{k}"), v);
    }
    w("usb/1-2/1-2:1.0/bInterfaceClass", "08");
    w("usb/1-2/1-2:1.0/bInterfaceSubClass", "06");
    w("usb/1-2/1-2:1.0/bInterfaceProtocol", "50");
    w(
        "usb/1-2/1-2:1.0/host0/target0/0:0:0:0/block/sdb/sdb1/partition",
        "1",
    );
    // telefon w fastboot
    w("usb/1-3/idVendor", "18d1");
    w("usb/1-3/idProduct", "d00d");
    w("usb/1-3/product", "Android Bootloader Interface");
    w("usb/1-3/busnum", "1");
    w("usb/1-3/devnum", "4");
    w("usb/1-3/1-3:1.0/bInterfaceClass", "ff");
    w("usb/1-3/1-3:1.0/bInterfaceSubClass", "42");
    w("usb/1-3/1-3:1.0/bInterfaceProtocol", "03");
    // modem Huawei jako pamięć masowa
    w("usb/1-4/idVendor", "12d1");
    w("usb/1-4/idProduct", "1446");
    w("usb/1-4/manufacturer", "HUAWEI");
    w("usb/1-4/product", "HUAWEI Mobile");
    w("usb/1-4/busnum", "1");
    w("usb/1-4/devnum", "5");
    w("usb/1-4/1-4:1.0/bInterfaceClass", "08");
    w("usb/1-4/1-4:1.0/bInterfaceSubClass", "06");
    w("usb/1-4/1-4:1.0/bInterfaceProtocol", "50");
    // urządzenia blokowe + montowania (sda1 = system)
    w("block/sdb/removable", "1");
    w("block/sdb/size", "15630336");
    w("block/sdb1/removable", "1");
    w("block/sdb1/size", "15626240");
    w("block/sdb1/partition", "1");
    w("block/sda1/removable", "0");
    w("block/sda1/size", "500000000");
    w("block/sda1/partition", "1");
    w(
        "mounts",
        "/dev/sda1 / ext4 rw 0 0\nproc /proc proc rw 0 0\n",
    );
    dir
}

fn roots(dir: &Path) -> Roots {
    Roots {
        usb: dir.join("usb"),
        block: dir.join("block"),
        mounts: dir.join("mounts"),
    }
}

#[test]
fn scan_sysfs_lsusb_classify_and_plans() {
    let dir = fake_root("scan");
    let mut snap = scan(&roots(&dir));
    assert!(snap.usb_root_present);
    assert_eq!(snap.devices.len(), 3);

    let pendrive = find_device(&snap.devices, "ABC123").unwrap();
    assert_eq!(pendrive.id(), "0781:5567");
    assert!(pendrive.tags.contains(&"mass-storage".to_string()));
    assert_eq!(pendrive.blocks.len(), 2); // sdb + sdb1
    assert_eq!(find_device(&snap.devices, "/dev/sdb1").unwrap().name, "1-2");
    assert_eq!(find_device(&snap.devices, "1:4").unwrap().name, "1-3");

    let fastboot = find_device(&snap.devices, "18d1:d00d").unwrap();
    assert!(fastboot.tags.contains(&"android-fastboot".to_string()));
    assert!(fastboot.tags.contains(&"android".to_string()));

    merge_lsusb(
        &mut snap.devices,
        "Bus 001 Device 003: ID 0781:5567 SanDisk Corp. Cruzer Blade\n",
    );
    assert_eq!(
        find_device(&snap.devices, "1-2")
            .unwrap()
            .lsusb_name
            .as_deref(),
        Some("SanDisk Corp. Cruzer Blade")
    );

    // plany: mount/eject pendrive'a tak, dysk systemowy nigdy
    assert_eq!(
        plan_mount(&snap.blocks, "/dev/sdb1")
            .unwrap()
            .command_line(),
        "udisksctl mount -b /dev/sdb1"
    );
    assert!(plan_mount(&snap.blocks, "/dev/sda1").is_err());
    assert_eq!(
        plan_eject(&snap.blocks, "sdb1", true)
            .unwrap()
            .command_line(),
        "udisksctl power-off -b /dev/sdb"
    );
    assert!(plan_format(&snap.blocks, "sdb1", "ext4", None, None).is_err());
    assert!(plan_format(&snap.blocks, "sdb1", "ext4", None, Some("/dev/sda1")).is_err());
    assert_eq!(
        plan_format(
            &snap.blocks,
            "sdb1",
            "ext4",
            Some("dane"),
            Some("/dev/sdb1")
        )
        .unwrap()
        .command_line(),
        "mkfs.ext4 -L dane /dev/sdb1"
    );
    assert_eq!(
        plan_modeswitch(&snap.devices, "12d1:1446", &ModeswitchOpts::default())
            .unwrap()
            .command_line(),
        "usb_modeswitch -v 0x12d1 -p 0x1446 -J"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_list_info_detect_dry_run_and_format_gate() {
    let dir = fake_root("cli");
    let bin = env!("CARGO_BIN_EXE_zlom-usb");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("ZLOM_USB_SYSFS", dir.join("usb"))
            .env("ZLOM_USB_BLOCK_SYSFS", dir.join("block"))
            .env("ZLOM_USB_MOUNTS", dir.join("mounts"))
            .output()
            .unwrap()
    };

    let out = run(&["-h"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("modeswitch"));

    let out = run(&["--json", "list"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.contains("\"ok\":true"), "{text}");
    assert!(text.contains("18d1:d00d"), "{text}");
    assert!(text.contains("android-fastboot"), "{text}");

    let out = run(&["info", "1-2"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("Cruzer Blade"));

    let out = run(&["detect"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.contains("fastboot"), "{text}");
    assert!(text.contains("modeswitch"), "{text}");

    let out = run(&["mount", "/dev/sdb1", "--dry-run"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("udisksctl mount -b /dev/sdb1"));

    // bez --yes i bez terminala: odmowa, nic się nie wykonuje
    let out = run(&["mount", "/dev/sdb1"]);
    assert!(!out.status.success());

    // format: brak --confirm-device, zły confirm i samo --yes — wszystko odrzucone
    for args in [
        vec!["format", "/dev/sdb1", "--fs", "vfat"],
        vec![
            "format",
            "/dev/sdb1",
            "--fs",
            "vfat",
            "--confirm-device",
            "/dev/sda1",
        ],
        vec![
            "format",
            "/dev/sdb1",
            "--fs",
            "vfat",
            "--confirm-device",
            "/dev/sdb1",
            "--yes",
        ],
    ] {
        let out = run(&args);
        assert!(!out.status.success(), "{args:?} nie powinno przejść");
    }
    // dry-run z dokładnym confirm pokazuje komendę i nic nie kasuje
    let out = run(&[
        "format",
        "/dev/sdb1",
        "--fs",
        "vfat",
        "--label",
        "pendrive",
        "--confirm-device",
        "/dev/sdb1",
        "--dry-run",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("mkfs.vfat -F 32 -n PENDRIVE /dev/sdb1"));

    // rdzeń MOULD
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/usb.mould");
    let out = run(&["mould", "check", example.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}
