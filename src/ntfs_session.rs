//! User-session NTFS operations through UDisks2, never sudo or fs repair.
use crate::{ntfs, ntfs_boot_capture, ntfs_flags, ntfs_hiber};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    time::Duration,
};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    proxy::{CacheProperties, MethodFlags},
    zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value},
};

const SERVICE: &str = "org.freedesktop.UDisks2";
const OPTIONS: &str = "ro,norecover,nosuid,nodev,noexec";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Mount,
    Unmount,
    Check,
    Flags,
    BootCapture,
    Hibernation,
}

#[derive(Debug, Clone)]
pub struct Request {
    op: Operation,
    uuid: String,
    capture_partuuid: Option<String>,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        let (capture_partuuid, target) = if op == "ntfs-boot-capture" {
            let (partition, uuid) = target
                .split_once('|')
                .ok_or("Use GPT-PARTUUID|NTFS-UUID.")?;
            (Some(ntfs_boot_capture::partition_id(partition)?), uuid)
        } else {
            (None, target)
        };
        let uuid = ntfs::Selection::parse(target)?.uuid().to_owned();
        let op = match op {
            "ntfs-mount-ro" => Operation::Mount,
            "ntfs-unmount" => Operation::Unmount,
            "ntfs-check" => Operation::Check,
            "ntfs-flags" => Operation::Flags,
            "ntfs-boot-capture" => Operation::BootCapture,
            "ntfs-hibernation" => Operation::Hibernation,
            _ => return Err("Invalid NTFS session action."),
        };
        Ok(Self {
            op,
            uuid,
            capture_partuuid,
        })
    }

    pub fn describe(&self, en: bool) -> String {
        let text = match (self.op, en) {
            (Operation::Mount, true) => {
                "Temporarily mount this exact NTFS partition through the desktop's UDisks service, read-only and without recovery. It may ask for authorization. Do not edit fstab."
            }
            (Operation::Mount, false) => {
                "通过桌面的 UDisks 服务临时只读挂载此 NTFS 分区。不进行恢复或修改 fstab，系统可能要求授权。"
            }
            (Operation::Unmount, true) => {
                "Unmount only the read-only session mount created by this Toolbox. May ask for authorization; never force or unmount an unrelated mount."
            }
            (Operation::Unmount, false) => {
                "只卸载本工具箱在当前会话创建的只读挂载。不强制卸载、不接管其他挂载，系统可能要求授权。"
            }
            (Operation::Flags, true) => {
                "Read the on-disk NTFS dirty bit of this exact unmounted partition. May ask for authorization. Does not check hibernation, mount, repair, or write."
            }
            (Operation::Flags, false) => {
                "只读取此未挂载 NTFS 分区的状态信息，系统可能要求授权。不检查 Windows 状态，不挂载、不修复、不写入分区。"
            }
            (Operation::BootCapture, true) => {
                "Privately save two 512-byte boot sectors from the selected unmounted NTFS GPT partition. UDisks may ask for authorization. Reads no files; does not mount, repair, or check Windows hibernation."
            }
            (Operation::BootCapture, false) => {
                "从选定且未挂载的 GPT 上的 NTFS 分区，只读保存两个 512 字节的引导扇区。系统可能要求授权。不读取用户文件，不挂载、不修复、不判断休眠。"
            }
            (Operation::Hibernation, true) => {
                "Read only the hibernation marker of this Toolbox-authenticated read-only NTFS mount. Does not mount, write, remove the hibernation file or establish write safety."
            }
            (Operation::Hibernation, false) => {
                "只在本工具箱创建的只读 NTFS 挂载中检查 Windows 休眠标记。不挂载、不写入、不删除文件，也不确认能否写入。"
            }
            (Operation::Check, true) => {
                "Ask UDisks for a read-only consistency check of this unmounted NTFS volume. Does not repair errors or mount the partition."
            }
            (Operation::Check, false) => {
                "通过 UDisks 对未挂载的 NTFS 分区做只读一致性检查。不修复、不挂载。"
            }
        };
        let mut plan = format!("{text}\n\nUUID={}", self.uuid);
        if let Some(partition) = &self.capture_partuuid {
            plan.push_str(&format!("  PARTUUID={partition}"));
        }
        plan
    }

    pub fn execute(&self) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other(
                "Run NTFS session actions as the regular desktop user.",
            ));
        }
        let runtime = PathBuf::from(format!("/run/user/{uid}"));
        private_dir(&runtime, uid)?;
        let state = runtime.join("steamos-toolbox-ntfs");
        match fs::DirBuilder::new().mode(0o700).create(&state) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        private_dir(&state, uid)?;
        let _lock = lock(&state.join(format!("{}.lock", self.uuid)), uid)?;
        let volume = ntfs::exact_volume(&self.uuid)?;
        if !matches!(self.op, Operation::Unmount | Operation::Hibernation) && volume.mounted() {
            return Err(io::Error::other("This NTFS partition is already mounted."));
        }
        if self.op == Operation::Mount {
            ntfs::ensure_no_fstab_entry(&volume)?;
        }
        if let Some(partition) = &self.capture_partuuid
            && !volume
                .partuuid()
                .is_some_and(|p| p.eq_ignore_ascii_case(partition))
        {
            return Err(io::Error::other(
                "GPT PARTUUID does not match the selected NTFS partition.",
            ));
        }
        let client = Udisks::resolve(
            &volume,
            matches!(self.op, Operation::Flags | Operation::BootCapture),
        )?;
        self.apply(&client, &state.join(format!("{}.json", self.uuid)))
    }

    fn apply(&self, api: &impl Backend, ledger: &Path) -> io::Result<String> {
        let points = api.mount_points()?;
        match self.op {
            Operation::Mount => {
                if !points.is_empty() {
                    return Err(io::Error::other(
                        "This volume is already mounted; Toolbox will not take it over.",
                    ));
                }
                // A former mount was removed externally or the session was torn down.
                if read_receipt(ledger)?.is_some() {
                    fs::remove_file(ledger)?;
                }
                let mountpoint = api.mount_ro()?;
                if api.mount_points()?.as_slice() != [mountpoint.as_str()] {
                    return Err(io::Error::other(
                        "The requested mount changed or cannot be verified; inspect it in the desktop disk manager.",
                    ));
                }
                let verified = api.identity(&mountpoint);
                let id = match verified {
                    Ok(id) => id,
                    Err(error) => {
                        if api
                            .mount_points()
                            .is_ok_and(|p| p.as_slice() == [mountpoint.as_str()])
                        {
                            let _ = api.unmount();
                        }
                        return Err(error);
                    }
                };
                let receipt = Receipt {
                    uuid: self.uuid.clone(),
                    mountpoint: mountpoint.clone(),
                    id,
                };
                if let Err(error) = write_receipt(ledger, &receipt) {
                    if api
                        .mount_points()
                        .is_ok_and(|p| p.as_slice() == [mountpoint.as_str()])
                        && api.identity(&mountpoint).is_ok_and(|id| id == receipt.id)
                    {
                        let _ = api.unmount();
                    }
                    return Err(error);
                }
                Ok(mountpoint)
            }
            Operation::Unmount => {
                let receipt = read_receipt(ledger)?
                    .ok_or_else(|| io::Error::other("No Toolbox mount receipt for this volume."))?;
                if receipt.uuid != self.uuid
                    || points.as_slice() != [receipt.mountpoint.as_str()]
                    || api.identity(&receipt.mountpoint)? != receipt.id
                {
                    return Err(io::Error::other(
                        "This mount does not match the Toolbox receipt; nothing was unmounted.",
                    ));
                }
                api.unmount()?;
                if !api.mount_points()?.is_empty() {
                    return Err(io::Error::other(
                        "UDisks reported success but the mount is still visible.",
                    ));
                }
                fs::remove_file(ledger)?;
                Ok(if receipt.mountpoint.is_empty() {
                    self.uuid.clone()
                } else {
                    receipt.mountpoint
                })
            }
            Operation::Hibernation => {
                let receipt = read_receipt(ledger)?.ok_or_else(|| {
                    io::Error::other("First mount this NTFS partition read-only with Toolbox.")
                })?;
                if receipt.uuid != self.uuid
                    || points.as_slice() != [receipt.mountpoint.as_str()]
                    || api.identity(&receipt.mountpoint)? != receipt.id
                {
                    return Err(io::Error::other(
                        "Mount no longer matches the Toolbox receipt.",
                    ));
                }
                let marker = api.hibernation(&receipt.mountpoint, &receipt.id)?;
                if api.mount_points()?.as_slice() != [receipt.mountpoint.as_str()]
                    || api.identity(&receipt.mountpoint)? != receipt.id
                {
                    return Err(io::Error::other("Mount changed during the check."));
                }
                Ok(format!("{}: {}", self.uuid, marker.report()))
            }
            Operation::Flags => {
                if !points.is_empty() {
                    return Err(io::Error::other(
                        "Unmount this NTFS partition before reading its flags.",
                    ));
                }
                Ok(format!("{}: {}", self.uuid, api.flags()?.report()))
            }
            Operation::BootCapture => {
                if !points.is_empty() {
                    return Err(io::Error::other(
                        "Unmount this partition before capturing its boot sectors.",
                    ));
                }
                let part = self
                    .capture_partuuid
                    .as_deref()
                    .ok_or_else(|| io::Error::other("A confirmed GPT PARTUUID is required."))?;
                api.capture_boot(part)
                    .map(|path| path.display().to_string())
            }
            Operation::Check => {
                if !points.is_empty() {
                    return Err(io::Error::other("Unmount this volume before checking it."));
                }
                api.check().and_then(|consistent| {
                    if consistent { Ok(format!("{}: consistent according to the UDisks read-only check.", self.uuid)) }
                    else { Err(io::Error::other("UDisks found an inconsistency. Nothing was repaired. Inspect the volume from Windows.")) }
                })
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Identity {
    mount_id: u64,
    device: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Receipt {
    uuid: String,
    mountpoint: String,
    id: Identity,
}

pub(crate) fn private_dir(path: &Path, uid: u32) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_dir()
        || info.uid() != uid
        || info.mode() & 0o077 != 0
        || path.canonicalize()? != path
    {
        return Err(io::Error::other(
            "Expected a private current-user runtime directory.",
        ));
    }
    Ok(())
}

pub(crate) fn lock(path: &Path, uid: u32) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.uid() != uid || info.nlink() != 1 || info.mode() & 0o077 != 0 {
        return Err(io::Error::other("Invalid NTFS lock file."));
    }
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other("Another NTFS action is active."));
    }
    Ok(file)
}

fn read_receipt(path: &Path) -> io::Result<Option<Receipt>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let info = file.metadata()?;
    if !info.is_file()
        || info.uid() != unsafe { libc::geteuid() }
        || info.nlink() != 1
        || info.mode() & 0o077 != 0
    {
        return Err(io::Error::other("Invalid NTFS mount receipt."));
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(io::Error::other("Oversized NTFS mount receipt."));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::other)
}

fn write_receipt(path: &Path, receipt: &Receipt) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().expect("runtime directory"))?;
    temp.write_all(&serde_json::to_vec(receipt).map_err(io::Error::other)?)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

pub(crate) trait Backend {
    fn mount_points(&self) -> io::Result<Vec<String>>;
    fn mount_ro(&self) -> io::Result<String>;
    fn identity(&self, point: &str) -> io::Result<Identity>;
    fn unmount(&self) -> io::Result<()>;
    fn check(&self) -> io::Result<bool>;
    fn flags(&self) -> io::Result<ntfs_flags::Flags>;
    fn capture_boot(&self, partition: &str) -> io::Result<PathBuf>;
    fn hibernation(&self, point: &str, identity: &Identity) -> io::Result<ntfs_hiber::Marker>;
}

pub(crate) type Dict<'a> = HashMap<&'a str, Value<'a>>;
pub(crate) struct Udisks {
    conn: Connection,
    object: OwnedObjectPath,
    device: u64,
    path: PathBuf,
    uuid: String,
}

impl Udisks {
    pub(crate) fn resolve(volume: &ntfs::Volume, persistent: bool) -> io::Result<Self> {
        let path = PathBuf::from("/dev").join(volume.name());
        let file = fs::symlink_metadata(&path)?;
        if !file.file_type().is_block_device()
            || !Path::new("/sys/class/block")
                .join(volume.name())
                .join("partition")
                .is_file()
        {
            return Err(io::Error::other(
                "The selected device is not a kernel block partition.",
            ));
        }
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
            (
                "path",
                Value::from(
                    path.to_str()
                        .ok_or_else(|| io::Error::other("Invalid device path."))?,
                ),
            ),
            ("uuid", Value::from(volume.uuid())),
        ]);
        let objects: Vec<OwnedObjectPath> = manager
            .call("ResolveDevice", &(spec, Dict::new()))
            .map_err(io::Error::other)?;
        let [object] = objects.as_slice() else {
            return Err(io::Error::other(
                "UDisks could not resolve one exact block device.",
            ));
        };
        let selected = Self {
            conn: conn.clone(),
            object: object.clone(),
            device: file.rdev(),
            path,
            uuid: volume.uuid().to_owned(),
        };
        selected.verify_block(persistent)?;
        Ok(selected)
    }

    pub(crate) fn proxy(&self, interface: &str) -> io::Result<Proxy<'_>> {
        zbus::blocking::proxy::Builder::<Proxy<'_>>::new(&self.conn)
            .destination(SERVICE)
            .map_err(io::Error::other)?
            .path(self.object.as_str())
            .map_err(io::Error::other)?
            .interface(interface.to_owned())
            .map_err(io::Error::other)?
            .cache_properties(CacheProperties::No)
            .build()
            .map_err(io::Error::other)
    }

    pub(crate) fn verify_block(&self, persistent: bool) -> io::Result<()> {
        let block = self.proxy("org.freedesktop.UDisks2.Block")?;
        let uuid: String = block.get_property("IdUUID").map_err(io::Error::other)?;
        let kind: String = block.get_property("IdType").map_err(io::Error::other)?;
        let dev: u64 = block
            .get_property("DeviceNumber")
            .map_err(io::Error::other)?;
        let ignored: bool = block.get_property("HintIgnore").map_err(io::Error::other)?;
        let config: Vec<(String, HashMap<String, OwnedValue>)> = block
            .get_property("Configuration")
            .map_err(io::Error::other)?;
        let stat = fs::symlink_metadata(&self.path)?;
        if !uuid.eq_ignore_ascii_case(&self.uuid)
            || kind != "ntfs"
            || ignored
            || dev != self.device
            || !stat.file_type().is_block_device()
            || stat.rdev() != dev
            || (!persistent && config.iter().any(|(source, _)| source == "fstab"))
        {
            return Err(io::Error::other(
                "The UDisks identity changed, or the device is managed by fstab.",
            ));
        }
        Ok(())
    }

    fn fs(&self) -> io::Result<Proxy<'_>> {
        self.proxy("org.freedesktop.UDisks2.Filesystem")
    }

    fn size_unmounted(&self) -> io::Result<u64> {
        self.verify_block(true)?;
        let capacity: u64 = self
            .proxy("org.freedesktop.UDisks2.Block")?
            .get_property("Size")
            .map_err(io::Error::other)?;
        let dev = format!("{}:{}", libc::major(self.device), libc::minor(self.device));
        let sysfs = Path::new("/sys/dev/block").join(&dev);
        let mountinfo = fs::read_to_string("/proc/self/mountinfo")?;
        if !(1024..).contains(&capacity)
            || capacity % 512 != 0
            || !sysfs.join("partition").is_file()
            || fs::read_to_string(sysfs.join("size"))?
                .trim()
                .parse::<u64>()
                .ok()
                .and_then(|sectors| sectors.checked_mul(512))
                != Some(capacity)
            || mountinfo
                .lines()
                .any(|line| line.split_ascii_whitespace().nth(2) == Some(dev.as_str()))
            || !self.mount_points()?.is_empty()
        {
            return Err(io::Error::other(
                "Cannot verify the size of an unmounted NTFS partition.",
            ));
        }
        Ok(capacity)
    }

    fn exact_gpt_ntfs(&self, expected: &str) -> io::Result<u64> {
        let capacity = self.size_unmounted()?;
        let part = self.proxy("org.freedesktop.UDisks2.Partition")?;
        let part_guid: String = part.get_property("UUID").map_err(io::Error::other)?;
        let kind: String = part.get_property("Type").map_err(io::Error::other)?;
        let length: u64 = part.get_property("Size").map_err(io::Error::other)?;
        let table: OwnedObjectPath = part.get_property("Table").map_err(io::Error::other)?;
        let table = Proxy::new(
            &self.conn,
            SERVICE,
            table,
            "org.freedesktop.UDisks2.PartitionTable",
        )
        .map_err(io::Error::other)?;
        let table_kind: String = table.get_property("Type").map_err(io::Error::other)?;
        if !part_guid.eq_ignore_ascii_case(expected)
            || !kind.eq_ignore_ascii_case("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7")
            || table_kind != "gpt"
            || capacity != length
        {
            return Err(io::Error::other(
                "Expected the matching GPT Microsoft Basic Data NTFS partition.",
            ));
        }
        Ok(capacity)
    }

    fn open_read_only(&self) -> io::Result<fs::File> {
        let options = Dict::from([("flags", Value::from(libc::O_EXCL | libc::O_CLOEXEC))]);
        let fd: OwnedFd = self
            .proxy("org.freedesktop.UDisks2.Block")?
            .call_with_flags(
                "OpenDevice",
                MethodFlags::AllowInteractiveAuth.into(),
                &("r", options),
            )
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other("UDisks returned no read-only descriptor."))?;
        let fd: std::os::fd::OwnedFd = fd.into();
        let file = fs::File::from(fd);
        self.verify_read_only(&file)?;
        Ok(file)
    }

    fn verify_read_only(&self, file: &fs::File) -> io::Result<()> {
        let mode = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        let meta = file.metadata()?;
        if mode < 0
            || mode & libc::O_ACCMODE != libc::O_RDONLY
            || mode & libc::O_PATH != 0
            || !meta.file_type().is_block_device()
            || meta.rdev() != self.device
        {
            return Err(io::Error::other(
                "Unexpected device or descriptor access mode.",
            ));
        }
        Ok(())
    }
}

impl Backend for Udisks {
    fn mount_points(&self) -> io::Result<Vec<String>> {
        let points: Vec<Vec<u8>> = self
            .fs()?
            .get_property("MountPoints")
            .map_err(io::Error::other)?;
        points
            .into_iter()
            .map(|p| {
                String::from_utf8(p.strip_suffix(&[0]).unwrap_or(&p).to_vec())
                    .map_err(io::Error::other)
            })
            .collect()
    }

    fn mount_ro(&self) -> io::Result<String> {
        self.verify_block(false)?;
        if !self.mount_points()?.is_empty() {
            return Err(io::Error::other("Device already mounted."));
        }
        let args = Dict::from([
            ("fstype", Value::from("ntfs")),
            ("options", Value::from(OPTIONS)),
        ]);
        self.fs()?
            .call_with_flags("Mount", MethodFlags::AllowInteractiveAuth.into(), &(args,))
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other("UDisks returned no mount path."))
    }

    fn identity(&self, point: &str) -> io::Result<Identity> {
        self.verify_block(false)?;
        let info = fs::read("/proc/self/mountinfo")?;
        let mount_id = verify_mountinfo(&info, point, &self.path)?;
        Ok(Identity {
            mount_id,
            device: self.device,
        })
    }

    fn unmount(&self) -> io::Result<()> {
        self.verify_block(false)?;
        self.fs()?
            .call_with_flags(
                "Unmount",
                MethodFlags::AllowInteractiveAuth.into(),
                &(Dict::new(),),
            )
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other("UDisks returned no unmount confirmation."))
    }

    fn hibernation(&self, point: &str, identity: &Identity) -> io::Result<ntfs_hiber::Marker> {
        self.verify_block(false)?;
        ntfs_hiber::inspect(Path::new(point), identity.mount_id)
    }

    fn flags(&self) -> io::Result<ntfs_flags::Flags> {
        let capacity = self.size_unmounted()?;
        let file = self.open_read_only()?;
        if self.size_unmounted()? != capacity {
            return Err(io::Error::other(
                "The partition size changed while opening it.",
            ));
        }
        ntfs_flags::inspect(&file, capacity, &self.uuid)
    }

    fn capture_boot(&self, partition: &str) -> io::Result<PathBuf> {
        let capacity = self.exact_gpt_ntfs(partition)?;
        let file = self.open_read_only()?;
        let uid = unsafe { libc::geteuid() };
        ntfs_boot_capture::save(
            &file,
            capacity,
            &self.uuid,
            partition,
            &ntfs::user_home()?,
            uid,
            || {
                self.verify_read_only(&file)?;
                if self.exact_gpt_ntfs(partition)? != capacity {
                    return Err(io::Error::other(
                        "The partition identity changed; no bundle was published.",
                    ));
                }
                Ok(())
            },
        )
    }

    fn check(&self) -> io::Result<bool> {
        self.verify_block(false)?;
        if !self.mount_points()?.is_empty() {
            return Err(io::Error::other("Device already mounted."));
        }
        self.fs()?
            .call_with_flags(
                "Check",
                MethodFlags::AllowInteractiveAuth.into(),
                &(Dict::new(),),
            )
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other("UDisks returned no check result."))
    }
}

fn decode_field(mut rest: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'\\'
            && tail.len() >= 3
            && tail[0] <= b'3'
            && tail[..3].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            out.push((tail[0] - b'0') * 64 + (tail[1] - b'0') * 8 + (tail[2] - b'0'));
            rest = &tail[3..];
        } else {
            out.push(byte);
            rest = tail;
        }
    }
    out
}

fn verify_mountinfo(records: &[u8], point: &str, path: &Path) -> io::Result<u64> {
    let root = Path::new("/run/media");
    let mountpoint = Path::new(point);
    if !mountpoint.starts_with(root) || mountpoint == root || point.chars().any(char::is_control) {
        return Err(io::Error::other(
            "UDisks did not return a desktop media mount path.",
        ));
    }
    let mut found = None;
    for record in records.split(|&b| b == b'\n').filter(|row| !row.is_empty()) {
        let fields = record.split(|&b| b == b' ').collect::<Vec<_>>();
        if fields.len() < 10 || decode_field(fields[4]) != point.as_bytes() {
            continue;
        }
        let flags = fields[5].split(|&b| b == b',').collect::<Vec<_>>();
        let Some(sep) = fields.iter().position(|&p| p == b"-") else {
            return Err(io::Error::other("Malformed mountinfo."));
        };
        let Some(source) = fields.get(sep + 2) else {
            return Err(io::Error::other("Mount source not available."));
        };
        let fstype = fields.get(sep + 1).copied().unwrap_or_default();
        if found.is_some()
            || !matches!(fstype, b"fuseblk" | b"ntfs" | b"ntfs3")
            || Path::new(OsStr::from_bytes(&decode_field(source))) != path
            || ![b"ro".as_slice(), b"nosuid", b"nodev", b"noexec"]
                .into_iter()
                .all(|flag| flags.contains(&flag))
        {
            return Err(io::Error::other(
                "The mount is ambiguous or does not have the expected read-only restrictions.",
            ));
        }
        found = Some(
            std::str::from_utf8(fields[0])
                .map_err(io::Error::other)?
                .parse::<u64>()
                .map_err(io::Error::other)?,
        );
    }
    found.ok_or_else(|| io::Error::other("The mount is not visible in this desktop session."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    const UUID: &str = "0123456789ABCDEF";
    const POINT: &str = "/run/media/test/Shared Disk";

    #[derive(Default)]
    struct Fake {
        point: RefCell<Option<String>>,
        mount_id: Cell<u64>,
        calls: RefCell<Vec<&'static str>>,
        fail_identity: Cell<bool>,
        consistent: Cell<bool>,
    }
    impl Backend for Fake {
        fn mount_points(&self) -> io::Result<Vec<String>> {
            Ok(self.point.borrow().iter().cloned().collect())
        }
        fn mount_ro(&self) -> io::Result<String> {
            self.calls.borrow_mut().push("mount");
            self.point.replace(Some(POINT.to_owned()));
            Ok(POINT.into())
        }
        fn identity(&self, _: &str) -> io::Result<Identity> {
            if self.fail_identity.get() {
                return Err(io::Error::other("wrong mount flags"));
            }
            Ok(Identity {
                mount_id: self.mount_id.get(),
                device: 4,
            })
        }
        fn unmount(&self) -> io::Result<()> {
            self.calls.borrow_mut().push("unmount");
            self.point.replace(None);
            Ok(())
        }
        fn hibernation(&self, _: &str, _: &Identity) -> io::Result<ntfs_hiber::Marker> {
            self.calls.borrow_mut().push("hibernation");
            Ok(ntfs_hiber::Marker::Found)
        }
        fn capture_boot(&self, _: &str) -> io::Result<PathBuf> {
            self.calls.borrow_mut().push("capture");
            Ok(PathBuf::from("/private/ntfs-boot-fixture"))
        }
        fn flags(&self) -> io::Result<ntfs_flags::Flags> {
            self.calls.borrow_mut().push("flags");
            Err(io::Error::other("No test disk"))
        }
        fn check(&self) -> io::Result<bool> {
            self.calls.borrow_mut().push("check");
            Ok(self.consistent.get())
        }
    }

    #[test]
    fn hibernation_requires_a_current_receipt_and_only_reads_the_marker() {
        let base = tempfile::tempdir().unwrap();
        let ledger = base.path().join("volume.json");
        let fake = Fake::default();
        let request = Request::parse("ntfs-hibernation", UUID).unwrap();
        assert!(request.apply(&fake, &ledger).is_err());
        assert!(fake.calls.borrow().is_empty());
        fake.mount_id.set(5);
        Request::parse("ntfs-mount-ro", UUID)
            .unwrap()
            .apply(&fake, &ledger)
            .unwrap();
        let output = request.apply(&fake, &ledger).unwrap();
        assert!(output.contains("Windows hibernation marker found"));
        fake.mount_id.set(8);
        assert!(request.apply(&fake, &ledger).is_err());
        assert_eq!(*fake.calls.borrow(), vec!["mount", "hibernation"]);
    }

    #[test]
    fn boot_capture_requires_both_identifiers_and_never_captures_a_mounted_part() {
        let op = "ntfs-boot-capture";
        let target = format!("e91f106a-b0c2-42d1-9053-a1c92838e760|{UUID}");
        assert!(Request::parse(op, UUID).is_err());
        assert!(Request::parse(op, &format!("/dev/fake|{UUID}")).is_err());
        let request = Request::parse(op, &target).unwrap();
        let fake = Fake::default();
        let tmp = tempfile::tempdir().unwrap();
        let ledger = tmp.path().join("unused.json");
        fake.point.replace(Some(POINT.to_owned()));
        assert!(request.apply(&fake, &ledger).is_err());
        assert!(fake.calls.borrow().is_empty());
        fake.point.replace(None);
        assert_eq!(
            request.apply(&fake, &ledger).unwrap(),
            "/private/ntfs-boot-fixture"
        );
        assert_eq!(*fake.calls.borrow(), ["capture"]);
        assert!(!ledger.exists());
    }

    #[test]
    fn flags_require_unmounted_partition_and_never_call_check_mount_or_repair() {
        let request = Request::parse("ntfs-flags", UUID).unwrap();
        let fake = Fake::default();
        fake.point.replace(Some(POINT.to_owned()));
        assert!(request.apply(&fake, Path::new("unused")).is_err());
        assert!(fake.calls.borrow().is_empty());
        fake.point.replace(None);
        assert!(request.apply(&fake, Path::new("unused")).is_err());
        assert_eq!(*fake.calls.borrow(), vec!["flags"]);
    }

    #[test]
    fn session_only_unmounts_matching_owned_mount() {
        let base = tempfile::tempdir().unwrap();
        let ledger = base.path().join("volume.json");
        let fake = Fake::default();
        let mount = Request::parse("ntfs-mount-ro", UUID).unwrap();
        let unmount = Request::parse("ntfs-unmount", UUID).unwrap();
        fake.point.replace(Some(POINT.to_owned()));
        assert!(mount.apply(&fake, &ledger).is_err());
        assert!(unmount.apply(&fake, &ledger).is_err());
        assert!(fake.calls.borrow().is_empty());
        fake.point.replace(None);
        fake.mount_id.set(21);
        assert_eq!(mount.apply(&fake, &ledger).unwrap(), POINT);
        fake.mount_id.set(22);
        assert!(unmount.apply(&fake, &ledger).is_err());
        fake.mount_id.set(21);
        assert_eq!(unmount.apply(&fake, &ledger).unwrap(), POINT);
        assert!(!ledger.exists());
        assert_eq!(*fake.calls.borrow(), ["mount", "unmount"]);
    }

    #[test]
    fn unsafe_mount_is_rolled_back_and_checks_never_mount_or_repair() {
        let base = tempfile::tempdir().unwrap();
        let ledger = base.path().join("volume.json");
        let fake = Fake::default();
        fake.fail_identity.set(true);
        assert!(
            Request::parse("ntfs-mount-ro", UUID)
                .unwrap()
                .apply(&fake, &ledger)
                .is_err()
        );
        let check = Request::parse("ntfs-check", UUID).unwrap();
        assert!(check.apply(&fake, &ledger).is_err());
        fake.consistent.set(true);
        assert!(check.apply(&fake, &ledger).is_ok());
        fake.point.replace(Some(POINT.to_owned()));
        assert!(check.apply(&fake, &ledger).is_err());
        assert!(!ledger.exists());
        assert_eq!(*fake.calls.borrow(), ["mount", "unmount", "check", "check"]);
    }

    #[test]
    fn mountinfo_requires_exact_escaped_target_source_and_readonly_flags() {
        let attrs = br"14 1 0:47 / /run/media/test/Shared\040Disk ro,nosuid,nodev,noexec - fuseblk /dev/sda2 ro";
        assert_eq!(
            verify_mountinfo(attrs, POINT, Path::new("/dev/sda2")).unwrap(),
            14
        );
        assert!(verify_mountinfo(attrs, POINT, Path::new("/dev/sdb2")).is_err());
        let wrong = br"14 1 0:47 / /run/media/test/Shared\040Disk rw,nodev - ntfs3 /dev/sda2 rw";
        assert!(verify_mountinfo(wrong, POINT, Path::new("/dev/sda2")).is_err());
    }
}
