//! Manage exactly one tagged read-only fstab entry through UDisks system authorization.
use crate::{
    ntfs,
    ntfs_session::{self, Backend, Dict, Udisks},
    safe_fs,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};
use zbus::{proxy::MethodFlags, zvariant::Value};

#[derive(Clone, Debug)]
pub struct Request {
    register: bool,
    uuid: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    uuid: String,
    token: String,
    uid: u32,
    gid: u32,
    original_sha512: String,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        let register = match op {
            "ntfs-register-ro" => true,
            "ntfs-unregister" => false,
            _ => return Err("Unknown persistent NTFS action."),
        };
        Ok(Self {
            register,
            uuid: ntfs::Selection::parse(target)?.uuid().to_owned(),
        })
    }

    pub fn describe(&self, en: bool) -> String {
        let text = match (self.register, en) {
            (true, true) => {
                "After system authorization, add one read-only, on-demand NTFS entry to fstab through UDisks. Save a private backup first. Do not mount, modify the NTFS partition, or reload the system now."
            }
            (true, false) => {
                "经系统授权后，通过 UDisks 写入一个只读、按需挂载的 NTFS fstab 条目，并先保存私有备份。不会立即挂载、写入 NTFS 或重载系统。"
            }
            (false, true) => {
                "After system authorization, remove only the unchanged fstab entry created by this Toolbox. Do not force unmounts or restore over other user changes. Reboot later to refresh systemd."
            }
            (false, false) => {
                "经系统授权后，仅撤销仍原样存在的工具箱 fstab 条目。不强制卸载、不覆盖其他配置。之后重启以让 systemd 重新读取。"
            }
        };
        format!(
            "{text}\n\nUUID={} · {}",
            self.uuid,
            ntfs::mount_point(&self.uuid)
        )
    }

    pub fn execute(&self) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        let gid = unsafe { libc::getegid() };
        if uid == 0 {
            return Err(io::Error::other(
                "Run the Toolbox as the regular desktop user.",
            ));
        }
        let root = ntfs::draft_root(&ntfs::user_home()?, uid)?;
        let _lock = ntfs_session::lock(
            &root.join(format!("ntfs-persistent-{}.lock", self.uuid)),
            uid,
        )?;
        let path = root.join(format!("ntfs-persistent-{}", self.uuid));
        let volume = ntfs::exact_volume(&self.uuid)?;
        if volume.mounted() {
            return Err(io::Error::other(
                "Close files and unmount this volume before changing its persistent configuration.",
            ));
        }
        let api = Udisks::resolve(&volume, true)?;
        if self.register {
            ntfs::ensure_no_fstab_entry(&volume)?;
            inspect_destination(&ntfs::mount_point(&self.uuid))?;
        }
        let entry = self.apply(&api, &path, uid, gid)?;
        let backup = if self.register {
            path
        } else {
            path.with_extension(format!("removed-{}", entry.token))
        };
        Ok(format!(
            "{}. Reboot later to refresh systemd. Private backup: {}",
            entry.mountpoint(),
            backup.display()
        ))
    }

    fn apply(
        &self,
        api: &impl Configuration,
        journal: &Path,
        uid: u32,
        gid: u32,
    ) -> io::Result<Entry> {
        api.require_unmounted()?;
        let current = api.snapshot()?;
        let desired = if self.register {
            if unsafe_config(&current, &self.uuid)? || api.fstab_items()? != 0 {
                return Err(io::Error::other(
                    "A configuration already exists for the device or mount point.",
                ));
            }
            let n = match load_journal(journal, &self.uuid, uid) {
                Ok(entry) => {
                    // A previous authorization may have been declined. Retry only the
                    // same documented intent while the complete original still matches.
                    if entry.original_sha512 != sha(&current) || entry.gid != gid {
                        return Err(io::Error::other(
                            "Saved draft is stale; inspect the saved fstab backup before retrying.",
                        ));
                    }
                    entry
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    begin_journal(journal, &self.uuid, uid, gid, &current)?
                }
                Err(e) => return Err(e),
            };
            if api.snapshot()? != current || api.fstab_items()? != 0 {
                return Err(io::Error::other("fstab changed before authorization."));
            }
            let result = api.change(&n, true);
            let after = api.snapshot()?;
            if line_count(&after, &n)? != 1 || collision_count(&after, &n.uuid)? != 1 {
                return Err(result.err().unwrap_or_else(|| io::Error::other("Registration was not confirmed uniquely. The recovery journal was kept; do not reapply blindly.")));
            }
            n
        } else {
            let n = load_journal(journal, &self.uuid, uid)?;
            if line_count(&current, &n)? != 1
                || collision_count(&current, &n.uuid)? != 1
                || api.fstab_items()? != 1
            {
                return Err(io::Error::other(
                    "Toolbox entry is missing, changed, or duplicated; nothing was removed.",
                ));
            }
            let result = api.change(&n, false);
            let after = api.snapshot()?;
            if line_count(&after, &n)? != 0 || collision_count(&after, &n.uuid)? != 0 {
                return Err(result.err().unwrap_or_else(|| {
                    io::Error::other(
                        "The removal could not be verified; the recovery journal was kept.",
                    )
                }));
            }
            // Keep the verified backup, but free the active journal name for future registration.
            let archived = journal.with_extension(format!("removed-{}", n.token));
            safe_fs::rename_new(journal, &archived)?;
            return Ok(n);
        };
        Ok(desired)
    }
}

impl Entry {
    fn mountpoint(&self) -> String {
        ntfs::mount_point(&self.uuid)
    }
    fn fsname(&self) -> String {
        format!("UUID={}", self.uuid)
    }
    fn options(&self) -> String {
        // ntfs3 rejects dirty volumes unless 'force' is set; this operation never sets it.
        format!(
            "ro,nosuid,nodev,noexec,nofail,x-systemd.automount,x-systemd.idle-timeout=60s,x-systemd.device-timeout=5s,uid={},gid={},umask=077,x-steamos-toolbox.id={}",
            self.uid, self.gid, self.token
        )
    }
    fn line(&self) -> [String; 6] {
        [
            self.fsname(),
            self.mountpoint(),
            "ntfs3".into(),
            self.options(),
            "0".into(),
            "0".into(),
        ]
    }
    fn dbus_fields(&self) -> Dict<'static> {
        fn bytes(mut s: String) -> Value<'static> {
            s.push('\0');
            Value::from(s.into_bytes())
        }
        Dict::from([
            ("fsname", bytes(self.fsname())),
            ("dir", bytes(self.mountpoint())),
            ("type", bytes("ntfs3".to_owned())),
            ("opts", bytes(self.options())),
            ("freq", Value::from(0_i32)),
            ("passno", Value::from(0_i32)),
        ])
    }
}

fn fields(data: &[u8]) -> io::Result<Vec<Vec<&str>>> {
    let text = std::str::from_utf8(data).map_err(io::Error::other)?;
    let rows: Vec<Vec<&str>> = text
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            (!line.is_empty() && !line.starts_with('#'))
                .then(|| line.split_ascii_whitespace().collect())
        })
        .collect();
    if rows.iter().any(|row| row.len() < 4) {
        return Err(io::Error::other(
            "Unexpected fstab syntax; refused to change it.",
        ));
    }
    Ok(rows)
}

fn line_count(data: &[u8], expected: &Entry) -> io::Result<usize> {
    let entry = expected.line();
    Ok(fields(data)?
        .iter()
        .filter(|row| row.as_slice() == entry)
        .count())
}

fn collision_count(data: &[u8], uuid: &str) -> io::Result<usize> {
    let point = ntfs::mount_point(uuid);
    Ok(fields(data)?
        .iter()
        .filter(|row| {
            let source = row[0].trim_matches('"');
            row[1] == point
                || source
                    .strip_prefix("UUID=")
                    .or_else(|| source.strip_prefix("/dev/disk/by-uuid/"))
                    .is_some_and(|tag| tag.trim_matches('"').eq_ignore_ascii_case(uuid))
        })
        .count())
}

fn unsafe_config(data: &[u8], uuid: &str) -> io::Result<bool> {
    Ok(collision_count(data, uuid)? > 0)
}

fn inspect_destination(point: &str) -> io::Result<()> {
    let root = Path::new("/mnt");
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "The mount parent /mnt is not a protected system directory.",
        ));
    }
    let mounts = fs::read_to_string("/proc/self/mountinfo")?;
    if mounts
        .lines()
        .any(|line| line.split_ascii_whitespace().nth(4) == Some(point))
    {
        return Err(io::Error::other(
            "The proposed mount point already has a mount or automount.",
        ));
    }
    let path = Path::new(point);
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(info)
            if info.is_dir()
                && info.uid() == 0
                && info.mode() & 0o022 == 0
                && fs::read_dir(path)?.next().is_none() =>
        {
            Ok(())
        }
        Ok(_) => Err(io::Error::other(
            "The proposed mount point is linked, nonempty, or not owned by root.",
        )),
        Err(e) => Err(e),
    }
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha512::digest(bytes))
}

fn load_journal(path: &Path, uuid: &str, uid: u32) -> io::Result<Entry> {
    ntfs::owned_dir(path, uid, 0o077)?;
    let entry: Entry = serde_json::from_slice(&ntfs::read_plain(&path.join("receipt.json"), 4096)?)
        .map_err(io::Error::other)?;
    let original = ntfs::read_plain(&path.join("fstab.before"), ntfs::CAP)?;
    if entry.uuid != uuid
        || entry.uid != uid
        || entry.token.len() != 32
        || !entry.token.bytes().all(|b| b.is_ascii_hexdigit())
        || sha(&original) != entry.original_sha512
    {
        return Err(io::Error::other(
            "Persistent mount receipt or backup is invalid.",
        ));
    }
    Ok(entry)
}

fn begin_journal(
    path: &Path,
    uuid: &str,
    uid: u32,
    gid: u32,
    original: &[u8],
) -> io::Result<Entry> {
    let mut nonce = [0_u8; 16];
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open("/dev/urandom")?
        .read_exact(&mut nonce)?;
    let token = nonce.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let entry = Entry {
        uuid: uuid.into(),
        token,
        uid,
        gid,
        original_sha512: sha(original),
    };
    let temp = tempfile::Builder::new()
        .prefix("ntfs-registration-")
        .tempdir_in(path.parent().expect("private draft root"))?;
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700))?;
    ntfs::new_file(temp.path(), "fstab.before", original)?;
    ntfs::new_file(
        temp.path(),
        "receipt.json",
        &serde_json::to_vec(&entry).map_err(io::Error::other)?,
    )?;
    fs::File::open(temp.path())?.sync_all()?;
    safe_fs::rename_new(temp.path(), path)?;
    fs::File::open(path.parent().expect("private draft root"))?.sync_all()?;
    Ok(entry)
}

trait Configuration {
    fn snapshot(&self) -> io::Result<Vec<u8>>;
    fn fstab_items(&self) -> io::Result<usize>;
    fn require_unmounted(&self) -> io::Result<()>;
    fn change(&self, entry: &Entry, add: bool) -> io::Result<()>;
}

impl Configuration for Udisks {
    fn snapshot(&self) -> io::Result<Vec<u8>> {
        ntfs::read_plain(Path::new(ntfs::FSTAB), ntfs::CAP)
    }

    fn fstab_items(&self) -> io::Result<usize> {
        let items: Vec<(
            String,
            std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
        )> = self
            .proxy("org.freedesktop.UDisks2.Block")?
            .get_property("Configuration")
            .map_err(io::Error::other)?;
        Ok(items.iter().filter(|(kind, _)| kind == "fstab").count())
    }

    fn require_unmounted(&self) -> io::Result<()> {
        self.verify_block(true)?;
        if !self.mount_points()?.is_empty() {
            return Err(io::Error::other("Device is still mounted."));
        }
        Ok(())
    }

    fn change(&self, entry: &Entry, add: bool) -> io::Result<()> {
        self.require_unmounted()?;
        let proxy = self.proxy("org.freedesktop.UDisks2.Block")?;
        let method = if add {
            "AddConfigurationItem"
        } else {
            "RemoveConfigurationItem"
        };
        proxy
            .call_with_flags(
                method,
                MethodFlags::AllowInteractiveAuth.into(),
                &(("fstab", entry.dbus_fields()), Dict::new()),
            )
            .map_err(io::Error::other)?
            .ok_or_else(|| {
                io::Error::other("No UDisks configuration reply. Inspect before retrying.")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const UUID: &str = "0123456789ABCDEF";
    const BASE: &[u8] = b"# existing config\nUUID=1234 / ext4 defaults 0 1\n";

    struct Fake {
        bytes: RefCell<Vec<u8>>,
        items: Cell<usize>,
        calls: RefCell<Vec<bool>>,
        fail: Cell<bool>,
    }

    impl Fake {
        fn new(data: &[u8]) -> Self {
            Self {
                bytes: RefCell::new(data.to_vec()),
                items: Cell::new(0),
                calls: RefCell::new(Vec::new()),
                fail: Cell::new(false),
            }
        }
    }

    impl Configuration for Fake {
        fn snapshot(&self) -> io::Result<Vec<u8>> {
            Ok(self.bytes.borrow().clone())
        }
        fn fstab_items(&self) -> io::Result<usize> {
            Ok(self.items.get())
        }
        fn require_unmounted(&self) -> io::Result<()> {
            Ok(())
        }
        fn change(&self, entry: &Entry, add: bool) -> io::Result<()> {
            self.calls.borrow_mut().push(add);
            if self.fail.get() {
                return Err(io::Error::other("Denied"));
            }
            let row = entry.line().join(" ") + "\n";
            if add {
                self.bytes.borrow_mut().extend_from_slice(row.as_bytes());
                self.items.set(1);
            } else {
                let text = String::from_utf8(self.bytes.borrow().clone()).unwrap();
                self.bytes.replace(text.replacen(&row, "", 1).into_bytes());
                self.items.set(0);
            }
            Ok(())
        }
    }

    #[test]
    fn preserves_original_and_unrelated_edits_across_register_and_remove() {
        let root = tempfile::tempdir().unwrap();
        let journal = root.path().join("record");
        let fake = Fake::new(BASE);
        let uid = unsafe { libc::geteuid() };
        let add = Request::parse("ntfs-register-ro", UUID).unwrap();
        let remove = Request::parse("ntfs-unregister", UUID).unwrap();
        let n = add.apply(&fake, &journal, uid, 1000).unwrap();
        assert_eq!(fs::read(journal.join("fstab.before")).unwrap(), BASE);
        assert_eq!(line_count(&fake.bytes.borrow(), &n).unwrap(), 1);
        assert!(n.options().starts_with("ro,nosuid,nodev,noexec,nofail,"));
        assert!(n.options().contains("x-systemd.automount"));
        assert!(!n.options().contains("force"));
        assert!(add.apply(&fake, &journal, uid, 1000).is_err());
        fake.bytes
            .borrow_mut()
            .extend_from_slice(b"UUID=5678 /another ext4 defaults 0 2\n");
        remove.apply(&fake, &journal, uid, 1000).unwrap();
        assert!(!journal.exists());
        assert!(
            journal
                .with_extension(format!("removed-{}", n.token))
                .join("fstab.before")
                .exists()
        );
        assert!(
            fake.bytes.borrow().starts_with(BASE)
                && fake
                    .bytes
                    .borrow()
                    .ends_with(b"/another ext4 defaults 0 2\n")
        );
        assert_eq!(*fake.calls.borrow(), [true, false]);
    }

    #[test]
    fn refuses_modified_rows_duplicates_external_config_and_backup_tampering() {
        let root = tempfile::tempdir().unwrap();
        let journal = root.path().join("record");
        let fake = Fake::new(BASE);
        let uid = unsafe { libc::geteuid() };
        let add = Request::parse("ntfs-register-ro", UUID).unwrap();
        let remove = Request::parse("ntfs-unregister", UUID).unwrap();
        fake.items.set(1);
        assert!(add.apply(&fake, &journal, uid, 1000).is_err());
        fake.items.set(0);
        let n = add.apply(&fake, &journal, uid, 1000).unwrap();
        let approved = fake.bytes.borrow().clone();
        let altered = String::from_utf8(approved.clone())
            .unwrap()
            .replace("ro,nosuid", "rw,nosuid");
        fake.bytes.replace(altered.into_bytes());
        assert!(remove.apply(&fake, &journal, uid, 1000).is_err());
        fake.bytes.replace(approved.clone());
        fake.bytes
            .borrow_mut()
            .extend_from_slice((n.line().join(" ") + "\n").as_bytes());
        assert!(remove.apply(&fake, &journal, uid, 1000).is_err());
        fake.bytes.replace(approved);
        fs::write(journal.join("fstab.before"), b"tampered").unwrap();
        assert!(remove.apply(&fake, &journal, uid, 1000).is_err());
        assert_eq!(*fake.calls.borrow(), [true]);
    }

    #[test]
    fn wire_format_matches_udisks_fstab_configuration_schema() {
        let e = Entry {
            uuid: UUID.into(),
            token: "a".repeat(32),
            uid: 1000,
            gid: 1000,
            original_sha512: sha(BASE),
        };
        type Payload = (
            (String, HashMap<String, OwnedValue>),
            HashMap<String, OwnedValue>,
        );
        use std::collections::HashMap;
        use zbus::zvariant::OwnedValue;
        let msg = zbus::Message::method_call(
            "/org/freedesktop/UDisks2/block_devices/sda1",
            "AddConfigurationItem",
        )
        .unwrap()
        .build(&(("fstab", e.dbus_fields()), Dict::new()))
        .unwrap();
        let ((kind, fields), options): Payload = msg.body().deserialize().unwrap();
        assert_eq!(kind, "fstab");
        assert!(options.is_empty());
        assert_eq!(
            i32::try_from(fields["passno"].try_clone().unwrap()).unwrap(),
            0
        );
        let source = Vec::<u8>::try_from(fields["fsname"].try_clone().unwrap()).unwrap();
        assert_eq!(source, b"UUID=0123456789ABCDEF\0");
    }

    #[test]
    fn failed_authorization_preserves_recovery_and_can_retry_same_intent() {
        let root = tempfile::tempdir().unwrap();
        let journal = root.path().join("record");
        let fake = Fake::new(BASE);
        let uid = unsafe { libc::geteuid() };
        let action = Request::parse("ntfs-register-ro", UUID).unwrap();
        fake.fail.set(true);
        assert!(action.apply(&fake, &journal, uid, 1000).is_err());
        assert_eq!(&*fake.bytes.borrow(), BASE);
        let first = load_journal(&journal, UUID, uid).unwrap();
        fake.fail.set(false);
        let second = action.apply(&fake, &journal, uid, 1000).unwrap();
        assert_eq!(first, second);
    }
}
