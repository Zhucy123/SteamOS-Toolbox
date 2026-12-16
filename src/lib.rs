pub mod actions;
pub mod advanced;
pub mod asklink;
pub mod cache;
pub mod catalog;
pub mod classic_admin;
pub mod classic_recovery;
pub mod clover;
pub mod cryo_memory;
pub mod decky;
pub mod decky_retirement;
pub mod decky_service;
pub mod decky_status;
pub mod decky_store;
pub mod device_tools;
pub mod dualboot;
pub mod flatpak;
pub mod gaming;
pub mod hosts;
pub mod hosts_system;
pub mod launchers;
mod legacy_anydesk;
pub mod lsfg;
pub mod lsfg_native;
pub mod maintenance;
pub mod memory_reset;
pub mod ntfs;
mod ntfs_boot_capture;
mod ntfs_flags;
mod ntfs_hiber;
pub mod ntfs_image;
pub mod ntfs_persistent;
pub mod ntfs_recovery;
pub mod ntfs_session;
pub mod preferences;
pub mod proton;
pub mod release_verify;
mod remote_desktop;
mod safe_fs;
pub mod shortcuts;
pub mod startup_cache;
pub mod swap_system;
pub mod system;
pub mod vendor_guides;
pub mod watt;
pub mod watt_legacy_anchor;
pub mod zram;
pub mod zram_runtime;
pub mod zram_system;

pub fn size(bytes: u64) -> String {
    for (threshold, unit) in [
        (1 << 40, "TiB"),
        (1 << 30, "GiB"),
        (1 << 20, "MiB"),
        (1 << 10, "KiB"),
    ] {
        if bytes >= threshold {
            return format!("{:.1} {unit}", bytes as f64 / threshold as f64);
        }
    }
    format!("{bytes} B")
}

mod swap_btrfs_subvolume;
