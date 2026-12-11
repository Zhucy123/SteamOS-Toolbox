//! Read-only identity and persistence checks for a dedicated swap subvolume
//! on an otherwise shared Btrfs filesystem.
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

pub(crate) const SUBVOL: &str = "/@steamos-toolbox-swap";
const TARGET: &str = "/var/lib/steamos_toolbox";

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut matches = text
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix(key).map(str::trim));
    let value = matches.next()?;
    matches.next().is_none().then_some(value)
}

pub(crate) fn valid_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(crate) const TOP: &str = "/var/lib/steamos_toolbox_btrfs_top";

pub(crate) fn mount_line(uuid: &str) -> String {
    format!("UUID={uuid} {TARGET} btrfs subvol={SUBVOL},nodev,nosuid,noexec,nofail 0 0")
}

pub(crate) fn filesystem_uuid(text: &str) -> Option<&str> {
    let (_, uuid) = text.lines().next()?.rsplit_once(" uuid: ")?;
    let uuid = uuid.trim();
    valid_uuid(uuid).then_some(uuid)
}

pub(crate) fn verify_shape(fd: &fs::File, rootid: &str, show: &str) -> io::Result<()> {
    let bad =
        || io::Error::other("Expected a writable, non-snapshot top-level Btrfs swap subvolume.");
    let id = rootid.trim().parse::<u64>().map_err(|_| bad())?;
    if id < 256
        || fd.metadata()?.ino() != 256
        || field(show, "Subvolume ID:").and_then(|s| s.parse().ok()) != Some(id)
        || field(show, "Parent ID:") != Some("5")
        || field(show, "Parent UUID:") != Some("-")
        || field(show, "Received UUID:") != Some("-")
    {
        return Err(bad());
    }
    Ok(())
}

fn exact_fstab(text: &str, uuid: &str) -> bool {
    let mut target = text.lines().filter_map(|line| {
        let fields: Vec<_> = line.split('#').next()?.split_ascii_whitespace().collect();
        (fields.get(1) == Some(&TARGET)).then_some(fields)
    });
    let Some(fields) = target.next() else {
        return false;
    };
    if target.next().is_some()
        || fields.len() != 6
        || !fields[0]
            .strip_prefix("UUID=")
            .is_some_and(|f| f.eq_ignore_ascii_case(uuid))
        || fields[2] != "btrfs"
        || fields[4..] != ["0", "0"]
    {
        return false;
    }
    let mut selected = 0;
    for opt in fields[3].split(',') {
        match opt {
            "subvol=/@steamos-toolbox-swap" => selected += 1,
            "defaults" | "rw" | "noatime" | "relatime" | "nodev" | "nosuid" | "noexec"
            | "nofail" | "discard=async" => (),
            _ => return false,
        }
    }
    selected == 1
}

pub(crate) fn verify(
    fd: &fs::File,
    rootid: &str,
    show: &str,
    filesystem_show: &str,
) -> io::Result<()> {
    let bad = || {
        io::Error::other(
            "Expected a non-snapshot, top-level Btrfs swap subvolume and a unique matching persistent fstab mount.",
        )
    };
    verify_shape(fd, rootid, show)?;
    let uuid = filesystem_uuid(filesystem_show).ok_or_else(bad)?;
    let dir = fs::symlink_metadata("/etc")?;
    if !dir.is_dir()
        || dir.uid() != 0
        || dir.mode() & 0o022 != 0
        || Path::new("/etc").canonicalize()? != Path::new("/etc")
    {
        return Err(bad());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open("/etc/fstab")?;
    let m = file.metadata()?;
    if !m.is_file() || m.uid() != 0 || m.mode() & 0o022 != 0 || m.len() > 1_048_576 {
        return Err(bad());
    }
    let mut text = String::new();
    file.take(1_048_577).read_to_string(&mut text)?;
    if text.len() as u64 != m.len() || !exact_fstab(&text, uuid) {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_competing_subvolume_fstab_entries_and_flags() {
        let uuid = "12b7ebc5-c708-4bad-9135-d7f7f157d688";
        let line = format!("UUID={uuid} {TARGET} btrfs defaults,subvol={SUBVOL} 0 0");
        assert!(exact_fstab(&line, uuid));
        assert!(exact_fstab(&mount_line(uuid), uuid));
        for wrong in [
            line.replace("defaults", "noauto"),
            line.replace("defaults", "bind"),
            line.replace("defaults", "subvolid=256"),
            line.replace(SUBVOL, "/@home"),
            format!("{line}\n{line}"),
        ] {
            assert!(!exact_fstab(&wrong, uuid));
        }
        assert!(!exact_fstab(&line, &uuid.replace("12b7", "aa77")));
    }
}
