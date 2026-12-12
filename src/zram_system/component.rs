//! Optional offline fallback for systems without the distribution generator.
//! Both files are fixed. No service reload, module loading or live swap changes.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::File;

// Extracted from Arch's signed zram-generator-1.2.1-1-x86_64.pkg.tar.zst.
// This binary requires GLIBC_2.39. Never accept a user-provided checksum.
const SHA: &str = "ec52309aa99a2cf7f428a1ee8d043d49ab50009a9a30c1ff52d25cd25c3dd316";
const SIZE: u64 = 776776;
const BIN: &str = "system-generators/zram-generator";
const UNIT: &str = "system/systemd-zram-setup@.service";
const CONTENT: &str = "# SteamOS Toolbox offline ZRAM component 1.2.1-1\n[Unit]\nDescription=Set up %i for swap\nAfter=dev-%i.device\nDefaultDependencies=false\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/etc/systemd/system-generators/zram-generator --setup-device %i\nExecStop=/etc/systemd/system-generators/zram-generator --reset-device %i\n";

fn invalid() -> io::Error {
    io::Error::other(
        "Expected the unchanged SteamOS Toolbox ZRAM component and no other generator or setup service.",
    )
}
fn binary(mut input: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut input).take(SIZE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != SIZE || format!("{:x}", Sha256::digest(&bytes)) != SHA {
        return Err(invalid());
    }
    Ok(bytes)
}

fn checked(path: &Path, uid: u32, exe: bool) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    owned_dir(path.parent().unwrap(), uid)?;
    if !meta.is_file()
        || meta.uid() != uid
        || meta.nlink() != 1
        || meta.mode() & 0o7777 != if exe { 0o755 } else { 0o644 }
    {
        return Err(invalid());
    }
    if exe {
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        binary(f)?;
    } else if protected_bytes(path, uid, true)? != CONTENT.as_bytes() {
        return Err(invalid());
    }
    Ok(true)
}

fn no_vendor(root: &Path) -> io::Result<()> {
    for base in ["run", "usr/lib", "usr/local/lib"] {
        for path in [BIN, UNIT] {
            absent(&root.join(base).join("systemd").join(path))?;
        }
    }
    Ok(())
}

pub(super) fn present(root: &Path, uid: u32) -> io::Result<bool> {
    let sys = root.join("etc/systemd");
    let bin = checked(&sys.join(BIN), uid, true)?;
    let unit = checked(&sys.join(UNIT), uid, false)?;
    if bin != unit {
        return Err(invalid());
    }
    if bin {
        no_vendor(root)?;
    }
    Ok(bin)
}

fn publish(sys: &Path, relative: &str, bytes: &[u8], mode: u32) -> io::Result<()> {
    // The temporary executable must never be visible in the generator search path.
    let mut tmp = tempfile::NamedTempFile::new_in(sys)?;
    tmp.write_all(bytes)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    tmp.as_file().sync_all()?;
    let target = sys.join(relative);
    tmp.persist_noclobber(&target).map_err(|e| e.error)?;
    File::open(target.parent().unwrap())?.sync_all()
}

pub(super) fn change(root: &Path, uid: u32, install: bool, input: impl Read) -> io::Result<()> {
    let sys = root.join("etc/systemd");
    owned_dir(&sys, uid)?;
    owned_dir(&sys.join("system"), uid)?;
    let dir = File::open(&sys)?;
    if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let gen_dir = sys.join("system-generators");
    let bin = sys.join(BIN);
    let unit = sys.join(UNIT);
    let has_bin = checked(&bin, uid, true)?;
    let has_unit = checked(&unit, uid, false)?;
    if install {
        no_vendor(root)?;
    }
    clean_policy(root, uid, true)?;
    // Exempt no active configuration. A parked drop-in is inert.
    bootstrap_conflicts(root, uid, Path::new(""))?;
    if !install {
        if !has_bin && !has_unit {
            return Err(invalid());
        }
        if has_bin {
            fs::remove_file(&bin)?;
            File::open(&gen_dir)?.sync_all()?;
        }
        if has_unit {
            fs::remove_file(&unit)?;
            File::open(sys.join("system"))?.sync_all()?;
        }
        return dir.sync_all();
    }
    if has_bin && has_unit {
        return Err(io::Error::other("ZRAM component already installed."));
    }
    let bytes = binary(input)?;
    match fs::DirBuilder::new().mode(0o755).create(&gen_dir) {
        Ok(()) => dir.sync_all()?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    owned_dir(&gen_dir, uid)?;
    if !has_unit {
        publish(&sys, UNIT, CONTENT.as_bytes(), 0o644)?;
    }
    if !has_bin && let Err(e) = publish(&sys, BIN, &bytes, 0o755) {
        if !has_unit && absent(&bin).is_ok() && checked(&unit, uid, false)? {
            fs::remove_file(&unit)?;
            File::open(sys.join("system"))?.sync_all()?;
        }
        return Err(e);
    }
    if !present(root, uid)? {
        return Err(invalid());
    }
    dir.sync_all()
}

pub(super) fn apply(install: bool) -> io::Result<()> {
    if crate::system::inspect().host_os != crate::system::HostOs::SteamOs
        || !cfg!(target_arch = "x86_64")
    {
        return Err(io::Error::other(
            "The offline component targets x86_64 SteamOS only.",
        ));
    }
    if install {
        let version = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) }.to_bytes();
        let minor = std::str::from_utf8(version)
            .ok()
            .and_then(|v| v.strip_prefix("2."))
            .and_then(|v| v.parse::<u32>().ok());
        if minor.is_none_or(|n| n < 39) {
            return Err(io::Error::other(
                "The pinned generator requires glibc 2.39 or later.",
            ));
        }
    }
    change(Path::new("/"), 0, install, io::stdin().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn blank() -> (tempfile::TempDir, u32) {
        let d = tempfile::tempdir().unwrap();
        for path in [
            "run/systemd/system",
            "etc/systemd/system",
            "sys/block",
            "proc",
        ] {
            fs::create_dir_all(d.path().join(path)).unwrap();
        }
        fs::write(d.path().join("proc/cmdline"), "quiet").unwrap();
        (d, unsafe { libc::geteuid() })
    }
    #[test]
    fn missing_generator_rejects_foreign_files_before_install_or_cleanup() {
        let (d, uid) = blank();
        let root = d.path();
        let unit = root.join("etc/systemd").join(UNIT);
        assert!(change(root, uid, true, &b"wrong"[..]).is_err());
        assert!(!unit.exists());
        fs::write(&unit, "external").unwrap();
        for install in [true, false] {
            assert!(change(root, uid, install, io::empty()).is_err());
        }
        assert_eq!(fs::read(&unit).unwrap(), b"external");
        fs::remove_file(&unit).unwrap();
        std::os::unix::fs::symlink("/dev/null", &unit).unwrap();
        assert!(change(root, uid, false, io::empty()).is_err());
        assert!(unit.is_symlink());
    }
    #[test]
    #[ignore = "requires the pinned Arch zram-generator fixture"]
    fn offline_generator_install_bootstrap_and_undo() {
        let (d, uid) = blank();
        let root = d.path();
        let bytes = fs::read(std::env::var_os("TOOLBOX_ZRAM_GENERATOR").unwrap()).unwrap();
        let install = || change(root, uid, true, &bytes[..]);
        let remove = || change(root, uid, false, io::empty());
        let sys = root.join("etc/systemd");
        let vendor = root.join("usr/lib/systemd").join(BIN);
        fs::create_dir_all(vendor.parent().unwrap()).unwrap();
        fs::write(&vendor, "vendor").unwrap();
        assert!(install().is_err());
        fs::remove_file(vendor).unwrap();
        install().unwrap();
        assert!(install().is_err());
        pristine_runtime(root, uid).unwrap();
        apply_at(root, uid, Operation::Bootstrap(zram::Profile::Balanced)).unwrap();
        assert!(remove().is_err());
        apply_at(root, uid, Operation::Rollback).unwrap();
        remove().unwrap();
        assert!(!sys.join(BIN).exists() && !sys.join(UNIT).exists());
        assert!(pristine_runtime(root, uid).is_err());
        publish(&sys, UNIT, CONTENT.as_bytes(), 0o644).unwrap();
        install().unwrap();
        assert!(present(root, uid).unwrap());
        fs::write(sys.join(BIN), "changed").unwrap();
        assert!(remove().is_err());
        assert!(sys.join(UNIT).exists());
    }
}
