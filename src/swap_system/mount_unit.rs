//! Stage, verify and remove a fixed boot-only mount unit. Never mount or start swap.
use super::*;
use crate::swap_btrfs_subvolume::{
    SUBVOL, TARGET, exact_fstab, filesystem_uuid, read_fstab, valid_uuid, verify_shape,
};
use std::{os::unix::ffi::OsStrExt, path::Component};

const MOUNT: &str = "var-lib-steamos_toolbox.mount";
const AUTOMOUNT: &str = "var-lib-steamos_toolbox.automount";

fn expected(uuid: &str, subvolume_id: u64) -> String {
    let uuid = uuid.to_ascii_lowercase();
    format!(
        "# Managed by SteamOS Toolbox\n[Unit]\nDescription=SteamOS Toolbox dedicated Btrfs swap mount\n\n[Mount]\nWhat=/dev/disk/by-uuid/{uuid}\nWhere={TARGET}\nType=btrfs\nOptions=subvolid={subvolume_id},nodev,nosuid,noexec\n"
    )
}

fn target_count(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let fields: Vec<_> = line
                .split('#')
                .next()
                .unwrap_or("")
                .split_ascii_whitespace()
                .collect();
            let Some(raw) = fields.get(1) else {
                return false;
            };
            // fstab's escapes are octal. Treat every octal byte as significant when comparing paths.
            let mut bytes = Vec::new();
            let mut rest = raw.as_bytes();
            while let Some((&next, tail)) = rest.split_first() {
                if next == b'\\'
                    && tail.len() >= 3
                    && tail[..3].iter().all(|b| matches!(b, b'0'..=b'7'))
                {
                    let octal = u16::from(tail[0] - b'0') * 64
                        + u16::from(tail[1] - b'0') * 8
                        + u16::from(tail[2] - b'0');
                    if let Ok(value) = u8::try_from(octal) {
                        bytes.push(value);
                        rest = &tail[3..];
                        continue;
                    }
                }
                bytes.push(next);
                rest = tail;
            }
            let path = Path::new(std::ffi::OsStr::from_bytes(&bytes));
            if !path.is_absolute() {
                return false;
            }
            let mut normalized = PathBuf::from("/");
            for part in path.components() {
                match part {
                    Component::Normal(v) => normalized.push(v),
                    Component::ParentDir => {
                        normalized.pop();
                    }
                    _ => {}
                }
            }
            normalized == Path::new(TARGET)
        })
        .count()
}

fn route_conflict() -> io::Error {
    io::Error::other(
        "A conflicting fstab mount, systemd unit, or drop-in exists for this swap path.",
    )
}

fn no_overrides(root: &Path, old_fstab: bool) -> io::Result<()> {
    for base in [
        "etc/systemd/system",
        "etc/systemd/system.control",
        "run/systemd/system",
        "run/systemd/system.control",
        "run/systemd/transient",
        "run/systemd/generator",
        "run/systemd/generator.early",
        "run/systemd/generator.late",
        "run/systemd/system.attached",
        "etc/systemd/system.attached",
        "usr/local/lib/systemd/system",
        "usr/lib/systemd/system",
        "usr/share/systemd/system",
        "lib/systemd/system",
    ] {
        let dir = root.join(base);
        for entry in [
            "mount.d",
            "var-.mount.d",
            "var-lib-.mount.d",
            "var-lib-steamos_toolbox.mount.d",
            AUTOMOUNT,
            "local-fs.target.wants/var-lib-steamos_toolbox.mount",
            "local-fs.target.requires/var-lib-steamos_toolbox.mount",
        ] {
            if old_fstab && base == "run/systemd/generator" && entry.starts_with("local-fs.target.")
            {
                continue;
            }
            absent(&dir.join(entry)).map_err(|_| route_conflict())?;
        }
        if base != SYS && !(old_fstab && base == "run/systemd/generator") {
            absent(&dir.join(MOUNT)).map_err(|_| route_conflict())?;
        }
    }
    Ok(())
}

fn exact_mount(file: &Path, uid: u32, uuid: &str) -> io::Result<u64> {
    let f = owned_file(file, uid, 0o644)?;
    let meta = f.metadata()?;
    if meta.nlink() != 1 || meta.len() > 1024 {
        return Err(invalid());
    }
    let mut body = String::new();
    f.take(1025).read_to_string(&mut body)?;
    let id = body
        .lines()
        .find_map(|line| {
            line.strip_prefix("Options=subvolid=")?
                .split(',')
                .next()?
                .parse::<u64>()
                .ok()
        })
        .ok_or_else(invalid)?;
    if id < 256 || body.len() as u64 != meta.len() || body != expected(uuid, id) {
        return Err(invalid());
    }
    Ok(id)
}

fn subvolume_id(rootid: &str) -> io::Result<u64> {
    rootid
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|&id| id >= 256)
        .ok_or_else(invalid)
}

pub(super) fn verify_persistence(uuid: &str, rootid: &str) -> io::Result<()> {
    let text = read_fstab()?;
    let root = Path::new("/");
    let file = root.join(SYS).join(MOUNT);
    if target_count(&text) == 1 && exact_fstab(&text, uuid) {
        absent(&file).map_err(|_| route_conflict())?;
        return no_overrides(root, true);
    }
    if target_count(&text) != 0 {
        return Err(route_conflict());
    }
    no_overrides(root, false)?;
    if exact_mount(&file, 0, uuid).ok() != Some(subvolume_id(rootid)?) {
        return Err(io::Error::other(
            "Expected a matching fstab or exact Toolbox Btrfs mount unit with the same subvolume ID.",
        ));
    }
    Ok(())
}

fn parse_uuid(bytes: &[u8; 36]) -> io::Result<&str> {
    let uuid = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    if !valid_uuid(uuid) {
        return Err(invalid());
    }
    Ok(uuid)
}

fn inspected_mount(target: &Path, data_lock: &File, uuid: &str) -> io::Result<u64> {
    let (id, mounts) = mount_scope(data_lock)?;
    let current = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(target)?;
    let before = data_lock.metadata()?;
    let now = current.metadata()?;
    if mount_scope(&current)?.0 != id
        || now.ino() != before.ino()
        || now.dev() != before.dev()
        || now.uid() != 0
        || now.mode() & 0o077 != 0
        || btrfs_mount_root(&mounts, id, target) != Some(SUBVOL)
    {
        return Err(invalid());
    }
    let tool = find_btrfs()?;
    let rootid = btrfs_output(&tool, &["inspect-internal", "rootid"], target)?;
    let shape = btrfs_output(&tool, &["subvolume", "show"], target)?;
    verify_shape(data_lock, &rootid, &shape)?;
    let fs = btrfs_output(&tool, &["filesystem", "show", "--raw"], target)?;
    if !single_device(&fs) || !filesystem_uuid(&fs).is_some_and(|u| u.eq_ignore_ascii_case(uuid)) {
        return Err(io::Error::other(
            "The mounted single-device Btrfs UUID does not match.",
        ));
    }
    require_writable(data_lock, None)?;
    subvolume_id(&rootid)
}

pub(super) fn register_mounted(bytes: &[u8; 36]) -> io::Result<()> {
    let uuid = parse_uuid(bytes)?;
    let root = Path::new("/");
    let target = data(root, 0, false)?;
    let data_lock = lock(&target)?;
    let sys = root.join(SYS);
    let _sys_lock = lock_system(&sys, 0)?;
    let verify = || -> io::Result<u64> {
        let id = inspected_mount(&target, &data_lock, uuid)?;
        if target_count(&read_fstab()?) != 0 {
            return Err(route_conflict());
        }
        no_overrides(root, false)?;
        Ok(id)
    };
    let id = verify()?;
    let path = sys.join(MOUNT);
    if exact_mount(&path, 0, uuid).ok() == Some(id) {
        return Ok(());
    }
    absent(&path)?;
    let mut stage = tempfile::NamedTempFile::new_in(&sys)?;
    stage.write_all(expected(uuid, id).as_bytes())?;
    stage
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    stage.as_file().sync_all()?;
    if verify()? != id {
        return Err(invalid());
    }
    stage.persist_noclobber(&path).map_err(|e| e.error)?;
    File::open(sys)?.sync_all()
}

pub(super) fn rollback(bytes: &[u8; 36]) -> io::Result<()> {
    let uuid = parse_uuid(bytes)?;
    let root = Path::new("/");
    let target = data(root, 0, false)?;
    let data_lock = lock(&target)?;
    let sys = root.join(SYS);
    let _lock = lock_system(&sys, 0)?;
    if reset_candidate(root, 0)? {
        return Err(io::Error::other(
            "Undo the pending swap boot registration first.",
        ));
    }
    let path = sys.join(MOUNT);
    if exact_mount(&path, 0, uuid)? != inspected_mount(&target, &data_lock, uuid)? {
        return Err(invalid());
    }
    fs::remove_file(path)?;
    File::open(sys)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_fstab_mount_aliases_and_uses_only_the_fixed_unit() {
        for line in [
            "UUID=a /var/lib/steamos_toolbox btrfs defaults 0 0",
            "UUID=a /var//lib/./steamos_toolbox/ btrfs defaults 0 0",
            r"UUID=a /var/lib/steamos\137toolbox btrfs defaults 0 0",
            "UUID=a /var/lib/other/../steamos_toolbox btrfs defaults 0 0",
        ] {
            assert_eq!(target_count(line), 1, "{line}");
        }
        assert_eq!(
            target_count("# UUID=a /var/lib/steamos_toolbox btrfs defaults 0 0"),
            0
        );
        assert_eq!(
            target_count("UUID=a /var/lib/unrelated btrfs defaults 0 0"),
            0
        );
        let body = expected("F9DC5420-CCD3-4E5C-8C90-B61252AEFE46", 257);
        assert!(body.contains("What=/dev/disk/by-uuid/f9dc5420-ccd3-4e5c-8c90-b61252aefe46"));
        assert!(body.contains("Options=subvolid=257,nodev,nosuid,noexec"));
        assert!(!body.contains("[Install]"));
    }
}
