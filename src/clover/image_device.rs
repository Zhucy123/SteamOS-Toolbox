//! One explicit GPT ESP may be opened through the system UDisks service.
//! This module has no device-writing method and accepts no device path.
use super::image;
use crate::ntfs_session::Dict;
use serde::Serialize;
use std::{
    fs::{self, File},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    proxy::{CacheProperties, MethodFlags},
    zvariant::{OwnedFd, OwnedObjectPath, Value},
};

const SERVICE: &str = "org.freedesktop.UDisks2";
const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Selection {
    partition: String,
    fat: String,
}

impl Selection {
    pub(super) fn parse(input: &str) -> Result<Self, &'static str> {
        let (part, fat) = input.split_once('|').ok_or("Use GPT-PARTUUID|FAT-UUID.")?;
        let (part, fat) = (part.to_ascii_lowercase(), fat.to_ascii_uppercase());
        let hex = |s: &str, size: usize, hyphens: &[usize]| {
            s.len() == size
                && s.bytes().enumerate().all(|(i, b)| {
                    if hyphens.contains(&i) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
                && s.bytes().any(|b| b.is_ascii_hexdigit() && b != b'0')
        };
        if !hex(&part, 36, &[8, 13, 18, 23]) || !hex(&fat, 9, &[4]) {
            return Err("Use nonzero GPT and FAT UUIDs, not a disk path.");
        }
        Ok(Self {
            partition: part,
            fat,
        })
    }

    pub(super) fn describe(&self) -> String {
        format!("PARTUUID={}  FAT UUID={}", self.partition, self.fat)
    }

    pub(super) fn capture(&self, root: &Path) -> io::Result<PathBuf> {
        let device = Device::resolve(self)?;
        let (number, size) = device.verify(self)?;
        let options = Dict::from([("flags", Value::from(libc::O_EXCL | libc::O_CLOEXEC))]);
        let fd: OwnedFd = device
            .proxy(&device.object, "Block")?
            .call_with_flags(
                "OpenDevice",
                MethodFlags::AllowInteractiveAuth.into(),
                &("r", options),
            )
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other("UDisks did not return a read-only ESP descriptor."))?;
        let fd: std::os::fd::OwnedFd = fd.into();
        let source = File::from(fd);
        let recheck = |f: &File| {
            require_descriptor(f, number)?;
            if device.verify(self)? != (number, size) {
                return Err(refuse());
            }
            Ok(())
        };
        recheck(&source)?;
        image::capture_device(source, size, root, &self.fat, self, recheck)
    }
}

fn refuse() -> io::Error {
    io::Error::other(
        "Cannot prove the same unmounted GPT FAT32 EFI partition; no image was published.",
    )
}

struct Device {
    conn: Connection,
    object: OwnedObjectPath,
}

impl Device {
    fn resolve(selection: &Selection) -> io::Result<Self> {
        // Never honor a caller-supplied bus address for this operation.
        let conn = Builder::address("unix:path=/run/dbus/system_bus_socket")
            .map_err(io::Error::other)?
            .method_timeout(Duration::from_secs(90))
            .build()
            .map_err(io::Error::other)?;
        let manager = Proxy::new(
            &conn,
            SERVICE,
            "/org/freedesktop/UDisks2/Manager",
            "org.freedesktop.UDisks2.Manager",
        )
        .map_err(io::Error::other)?;
        let spec = Dict::from([
            ("partuuid", Value::from(selection.partition.as_str())),
            ("uuid", Value::from(selection.fat.as_str())),
        ]);
        let found: Vec<OwnedObjectPath> = manager
            .call("ResolveDevice", &(spec, Dict::new()))
            .map_err(io::Error::other)?;
        let [object] = found.as_slice() else {
            return Err(refuse());
        };
        Ok(Self {
            conn: conn.clone(),
            object: object.clone(),
        })
    }

    fn proxy(&self, object: &OwnedObjectPath, interface: &str) -> io::Result<Proxy<'_>> {
        zbus::blocking::proxy::Builder::<Proxy<'_>>::new(&self.conn)
            .destination(SERVICE)
            .map_err(io::Error::other)?
            .path(object.as_str().to_owned())
            .map_err(io::Error::other)?
            .interface(format!("org.freedesktop.UDisks2.{interface}"))
            .map_err(io::Error::other)?
            .cache_properties(CacheProperties::No)
            .build()
            .map_err(io::Error::other)
    }

    fn verify(&self, expected: &Selection) -> io::Result<(u64, u64)> {
        let part = self.proxy(&self.object, "Partition")?;
        let part_uuid: String = part.get_property("UUID").map_err(io::Error::other)?;
        let part_type: String = part.get_property("Type").map_err(io::Error::other)?;
        let table: OwnedObjectPath = part.get_property("Table").map_err(io::Error::other)?;
        let table_type: String = self
            .proxy(&table, "PartitionTable")?
            .get_property("Type")
            .map_err(io::Error::other)?;
        let part_size: u64 = part.get_property("Size").map_err(io::Error::other)?;
        let block = self.proxy(&self.object, "Block")?;
        let usage: String = block.get_property("IdUsage").map_err(io::Error::other)?;
        let kind: String = block.get_property("IdType").map_err(io::Error::other)?;
        let fat_uuid: String = block.get_property("IdUUID").map_err(io::Error::other)?;
        let ignored: bool = block.get_property("HintIgnore").map_err(io::Error::other)?;
        let number: u64 = block
            .get_property("DeviceNumber")
            .map_err(io::Error::other)?;
        let bytes: u64 = block.get_property("Size").map_err(io::Error::other)?;
        let mounts: Vec<Vec<u8>> = self
            .proxy(&self.object, "Filesystem")?
            .get_property("MountPoints")
            .map_err(io::Error::other)?;
        if table_type != "gpt"
            || !part_type.eq_ignore_ascii_case(ESP_TYPE)
            || !part_uuid.eq_ignore_ascii_case(&expected.partition)
            || usage != "filesystem"
            || kind != "vfat"
            || ignored
            || !fat_uuid.eq_ignore_ascii_case(&expected.fat)
            || !mounts.is_empty()
            || !(512..=image::MAX).contains(&bytes)
            || bytes != part_size
        {
            return Err(refuse());
        }
        let dev = format!("{}:{}", libc::major(number), libc::minor(number));
        let sysfs = Path::new("/sys/dev/block").join(&dev);
        if !sysfs.join("partition").is_file()
            || fs::read_to_string(sysfs.join("size"))?
                .trim()
                .parse::<u64>()
                .ok()
                .and_then(|n| n.checked_mul(512))
                != Some(bytes)
            || mounted_here(&fs::read_to_string("/proc/self/mountinfo")?, &dev)
        {
            return Err(refuse());
        }
        Ok((number, bytes))
    }
}

fn mounted_here(mountinfo: &str, device: &str) -> bool {
    mountinfo
        .lines()
        .any(|line| line.split_ascii_whitespace().nth(2) == Some(device))
}

fn require_descriptor(file: &File, expected: u64) -> io::Result<()> {
    let m = file.metadata()?;
    let mode = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if !m.file_type().is_block_device()
        || m.rdev() != expected
        || mode < 0
        || mode & libc::O_ACCMODE != libc::O_RDONLY
        || mode & libc::O_PATH != 0
    {
        return Err(refuse());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "expects a disposable, exclusively opened read-only CI loop descriptor"]
    fn captures_real_read_only_loop_descriptor() {
        use std::os::fd::FromRawFd;
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        assert_ne!(unsafe { libc::geteuid() }, 0);
        let fd = std::env::var("TOOLBOX_ESP_FIXTURE_FD")
            .unwrap()
            .parse::<i32>()
            .unwrap();
        assert!(fd > 2);
        let source = unsafe { File::from_raw_fd(fd) };
        let device = source.metadata().unwrap().rdev();
        assert_eq!(libc::major(device), 7);
        require_descriptor(&source, device).unwrap();
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        let root = super::super::drafts(&home, unsafe { libc::geteuid() }).unwrap();
        let id = Selection::parse("7ae05710-01b7-41e5-acab-e0bdd04174a7|1357-2468").unwrap();
        let note = image::capture_device(
            source,
            64 * 1024 * 1024,
            &root,
            &id.fat,
            &id,
            |descriptor| require_descriptor(descriptor, device),
        )
        .unwrap();
        assert!(note.join("ESP.img").is_file());
        assert!(note.join("source-v1.json").is_file());
        eprintln!("Exclusive read-only block descriptor captured a complete FAT32 image.");
    }

    #[test]
    fn capture_rejects_paths_duplicates_non_hex_and_zero_id() {
        let part = "7ae05710-01b7-41e5-acab-e0bdd04174a7";
        let select = Selection::parse(&format!("{part}|aBcD-abcd")).unwrap();
        assert_eq!(select.fat, "ABCD-ABCD");
        for input in [
            String::from("/dev/sda"),
            format!("{part}|0000-0000"),
            format!("{part}|ABCD-ABCG"),
            format!("{part}|1234-5678|/dev/loop1"),
        ] {
            assert!(Selection::parse(&input).is_err());
        }
        assert!(mounted_here(
            "44 3 7:15 / /tmp/x rw - vfat /dev/loop15 rw",
            "7:15"
        ));
        assert!(!mounted_here(
            "44 3 7:15 / /tmp/x rw - vfat /dev/loop15 rw",
            "7:1"
        ));
        assert!(require_descriptor(&tempfile::tempfile().unwrap(), 0).is_err());
    }
}
