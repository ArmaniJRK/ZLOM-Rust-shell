//! ZLOM-USB — zarządzanie urządzeniami USB środowiska ZLOM.
//!
//! Rdzeń Rust: lista urządzeń z `/sys/bus/usb/devices` wzbogacona
//! o `lsusb` (gdy dostępne), info, wykrywanie Android ADB /
//! fastboot / Heimdall (tryb download Samsunga) i modemów do
//! usb_modeswitch, mount/umount/eject nośników removable przez
//! udisksctl, helper modeswitch i format za podwójnym
//! potwierdzeniem zgodnym z urządzeniem. Nic nie flashuje.
//!
//! Rdzeń MOULD obok (`mould_core`, jak w SWAPSRV): parser/kompilator
//! języka MOULD + Translations, komenda
//! `zlom-usb mould check|info|emit|run`.

pub mod json;
pub mod mould_core;
pub mod swapsrv_autostart;
pub mod usb;

pub use usb::{
    classify, find_block, find_device, human_size, merge_lsusb, normalize_block_input, parent_disk,
    parse_lsusb, parse_mounts, plan_eject, plan_format, plan_modeswitch, plan_mount, plan_umount,
    run_capped, scan, tools_status, valid_block_name, which, BlockDev, CmdOut, Interface,
    ModeswitchOpts, Planned, Roots, Snapshot, UsbDevice, FORMAT_FS, MODESWITCH_KNOWN, TOOLS,
};
