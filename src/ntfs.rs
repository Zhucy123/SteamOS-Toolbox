//! Read-only NTFS discovery and user-owned fstab rehearsal. Never mounts or repairs a disk.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) const CAP: u64 = 1024 * 1024;
pub(crate) const FSTAB: &str = "/etc/fstab";
const DRAFTS: &str = ".steamos-toolbox-drafts";

#[derive(Debug, Deserialize)]
struct Devices {
    blockdevices: Vec<Volume>,
}

#[derive(Debug, Deserialize)]
pub struct Volume {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    fstype: Option<String>,
    uuid: Option<String>,
    mountpoint: Option<String>,
    pub fsavail: Option<u64>,
    label: Option<String>,
    partuuid: Option<String>,
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 16 && value.bytes().all(|ch| ch.is_ascii_hexdigit())
}

fn usable(v: &Volume) -> bool {
    v.kind == "part"
        && v.fstype.as_deref() == Some("ntfs")
        && v.uuid.as_deref().is_some_and(valid_uuid)
        && !v.name.is_empty()
        && v.name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

impl Volume {
    pub fn uuid(&self) -> &str {
        self.uuid.as_deref().unwrap_or_default()
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn partuuid(&self) -> Option<&str> {
        self.partuuid.as_deref()
    }
    pub fn display_name(&self) -> String {
        let label = self.label.as_deref().unwrap_or_default().trim();
        if label.is_empty() || label.chars().any(char::is_control) {
            return self.name.clone();
        }
        format!("{label} ({})", self.name)
    }

    fn matches_source(&self, source: &str) -> bool {
        let id = source.trim_matches('"');
        let by_uuid = id
            .strip_prefix("UUID=")
            .or_else(|| id.strip_prefix("/dev/disk/by-uuid/"))
            .is_some_and(|x| x.trim_matches('"').eq_ignore_ascii_case(self.uuid()));
        let by_label = self.label.as_ref().is_some_and(|label| {
            [
                format!("LABEL={}", fstab_escape(label)),
                format!("/dev/disk/by-label/{}", fstab_escape(label)),
            ]
            .contains(&id.to_owned())
        });
        let by_part = self.partuuid.as_ref().is_some_and(|part| {
            [
                format!("PARTUUID={part}"),
                format!("/dev/disk/by-partuuid/{part}"),
            ]
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(id))
        });
        id == format!("/dev/{}", self.name) || by_uuid || by_label || by_part
    }

    pub fn configured(&self, fstab: &str) -> bool {
        fstab.lines().any(|line| {
            let mut fields = line
                .split('#')
                .next()
                .unwrap_or_default()
                .split_ascii_whitespace();
            fields
                .next()
                .is_some_and(|source| self.matches_source(source))
                && fields.count() >= 3
        })
    }

    // A fuseblk mount alone does not identify NTFS. Match the device already
    // identified by lsblk and the exact mount point, including escaped spaces.
    pub fn mount_mode(&self, mountinfo: &str) -> Option<&'static str> {
        let point = fstab_escape(self.mountpoint.as_deref()?);
        let device = format!("/dev/{}", self.name);
        let mut matches = mountinfo.lines().filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let mut fields = left.split_ascii_whitespace();
            if fields.nth(4)? != point {
                return None;
            }
            let options = fields.next()?;
            let mut fs = right.split_ascii_whitespace();
            if fs.nth(1)? != device {
                return None;
            }
            let super_options = fs.next()?;
            let has = |field: &str, mode: &str| field.split(',').any(|o| o == mode);
            if has(options, "ro") || has(super_options, "ro") {
                Some("ro")
            } else if has(options, "rw") && has(super_options, "rw") {
                Some("rw")
            } else {
                None
            }
        });
        let mode = matches.next()?;
        matches.next().is_none().then_some(mode)
    }

    pub fn mounted(&self) -> bool {
        self.mountpoint.as_ref().is_some_and(|m| !m.is_empty())
    }
}

#[derive(Clone, Debug)]
pub struct Selection(String);

impl Selection {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        if !valid_uuid(value) {
            return Err("Use the 16-hex-character filesystem UUID from Advanced.");
        }
        Ok(Self(value.to_ascii_uppercase()))
    }

    pub(crate) fn uuid(&self) -> &str {
        &self.0
    }

    pub fn preview_line(&self) -> String {
        let (uid, gid) = user_ids();
        mount_line(&self.0, uid, gid)
    }

    pub fn export(&self) -> io::Result<PathBuf> {
        let (uid, gid) = user_ids();
        if uid == 0 {
            return Err(io::Error::other("Run the Toolbox as a regular user."));
        }
        let home = user_home()?;
        let current = read_plain(Path::new(FSTAB), CAP)?;
        stage(&home, &current, &discover()?, &self.0, uid, gid)
    }
}

fn user_ids() -> (u32, u32) {
    unsafe { (libc::geteuid(), libc::getegid()) }
}

pub fn gpt_capture_selector(part: &str, uuid: &str) -> Option<String> {
    let part = crate::ntfs_boot_capture::partition_id(part).ok()?;
    let uuid = Selection::parse(uuid).ok()?;
    Some(format!("{part}|{}", uuid.uuid()))
}

pub fn discover() -> io::Result<Vec<Volume>> {
    let mut child = Command::new("lsblk")
        .args([
            "--json",
            "--list",
            "--bytes",
            "--output",
            "NAME,TYPE,FSTYPE,UUID,MOUNTPOINT,LABEL,PARTUUID,FSAVAIL",
        ])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let stream = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("Missing lsblk output."))?;
    let output = thread::spawn(move || {
        let mut bytes = Vec::new();
        stream.take(CAP + 1).read_to_end(&mut bytes).map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(io::Error::other("lsblk failed.")),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match result {
                    Err(e) => e,
                    _ => io::Error::new(io::ErrorKind::TimedOut, "lsblk timed out."),
                });
            }
        }
    }
    while !output.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    if !output.is_finished() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "lsblk output timed out.",
        ));
    }
    let bytes = output
        .join()
        .map_err(|_| io::Error::other("lsblk reader failed."))??;
    if bytes.len() as u64 > CAP {
        return Err(io::Error::other("lsblk output too large."));
    }
    let items: Devices = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    Ok(items.blockdevices.into_iter().filter(usable).collect())
}

pub(crate) fn exact_volume(uuid: &str) -> io::Result<Volume> {
    let mut matching = discover()?
        .into_iter()
        .filter(|v| v.uuid().eq_ignore_ascii_case(uuid));
    let one = matching
        .next()
        .ok_or_else(|| io::Error::other("Exact NTFS UUID not found."))?;
    if matching.next().is_some() {
        return Err(io::Error::other("Duplicate NTFS UUID."));
    }
    Ok(one)
}

pub(crate) fn ensure_no_fstab_entry(volume: &Volume) -> io::Result<()> {
    let original = read_plain(Path::new(FSTAB), CAP)?;
    let (uid, gid) = user_ids();
    proposed(
        &original,
        std::slice::from_ref(volume),
        volume.uuid(),
        uid,
        gid,
    )
    .map(drop)
}

pub(crate) fn mount_point(tag: &str) -> String {
    format!("/mnt/steamos-ntfs-{}", tag.to_ascii_lowercase())
}

fn mount_line(tag: &str, uid: u32, gid: u32) -> String {
    format!(
        "UUID={} {} ntfs3 ro,nofail,x-systemd.device-timeout=5s,uid={uid},gid={gid},umask=077 0 0",
        tag.to_ascii_uppercase(),
        mount_point(tag)
    )
}

fn fstab_escape(s: &str) -> String {
    s.replace('\\', "\\134")
        .replace(' ', "\\040")
        .replace('\t', "\\011")
}

fn proposed(
    current: &[u8],
    volumes: &[Volume],
    tag: &str,
    uid: u32,
    gid: u32,
) -> io::Result<Vec<u8>> {
    let mut matching = volumes
        .iter()
        .filter(|v| usable(v) && v.uuid().eq_ignore_ascii_case(tag));
    let v = matching
        .next()
        .ok_or_else(|| io::Error::other("Selected NTFS partition not found."))?;
    if matching.next().is_some() || v.mounted() {
        return Err(io::Error::other(
            "The UUID is duplicated or the selected partition is already mounted.",
        ));
    }
    let text = std::str::from_utf8(current).map_err(io::Error::other)?;
    let point = mount_point(tag);
    for record in text.lines() {
        let line = record.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        if fields.len() < 4 {
            return Err(io::Error::other(
                "Unrecognised fstab line; refusing to produce a shadow copy.",
            ));
        }
        let source = fields[0];
        if fields[1] == point || v.matches_source(source) {
            return Err(io::Error::other(
                "fstab already contains the selected volume or mount point.",
            ));
        }
    }
    let mut next = current.to_vec();
    if !next.is_empty() && !next.ends_with(b"\n") {
        next.push(b'\n');
    }
    next.extend_from_slice(mount_line(tag, uid, gid).as_bytes());
    next.push(b'\n');
    Ok(next)
}

pub(crate) fn read_plain(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.len() > cap {
        return Err(io::Error::other("Expected a bounded regular file."));
    }
    let mut result = Vec::new();
    f.take(cap + 1).read_to_end(&mut result)?;
    if result.len() as u64 > cap {
        return Err(io::Error::other("File too large."));
    }
    Ok(result)
}

pub(crate) fn owned_dir(path: &Path, owner: u32, mask: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != owner || m.mode() & mask != 0 {
        return Err(io::Error::other(
            "Draft location is not a real private directory owned by the current user.",
        ));
    }
    Ok(())
}

pub(crate) fn user_home() -> io::Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Absolute HOME is required."))?
        .canonicalize()
}

pub(crate) fn draft_root(home: &Path, owner: u32) -> io::Result<PathBuf> {
    owned_dir(home, owner, 0o022)?;
    let root = home.join(DRAFTS);
    match fs::DirBuilder::new().mode(0o700).create(&root) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    owned_dir(&root, owner, 0o077)?;
    Ok(root)
}

#[derive(Serialize, Deserialize)]
struct Checks {
    original: String,
    draft: String,
}

fn fingerprint(data: &[u8]) -> String {
    format!("{:x}", Sha512::digest(data))
}

pub(crate) fn new_file(dir: &Path, name: &str, content: &[u8]) -> io::Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(content)?;
    f.as_file().sync_all()?;
    f.persist_noclobber(dir.join(name)).map_err(|e| e.error)?;
    Ok(())
}

fn stage(
    home: &Path,
    original: &[u8],
    volumes: &[Volume],
    tag: &str,
    uid: u32,
    gid: u32,
) -> io::Result<PathBuf> {
    let draft = proposed(original, volumes, tag, uid, gid)?;
    let root = draft_root(home, uid)?;
    let bundle = tempfile::Builder::new().prefix("ntfs-").tempdir_in(root)?;
    let path = bundle.path();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    owned_dir(path, uid, 0o077)?;
    new_file(path, "fstab.backup", original)?;
    new_file(path, "fstab.preview", &draft)?;
    let checks = Checks {
        original: fingerprint(original),
        draft: fingerprint(&draft),
    };
    new_file(
        path,
        "checks.json",
        &serde_json::to_vec(&checks).map_err(io::Error::other)?,
    )?;
    Ok(bundle.keep())
}

#[derive(Clone, Debug)]
pub struct Rollback(String);

impl Rollback {
    pub fn parse(s: &str) -> Result<Self, &'static str> {
        let Some(suffix) = s.strip_prefix("ntfs-") else {
            return Err("Enter the ntfs- draft folder name.");
        };
        if !(5..=24).contains(&suffix.len()) || !suffix.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err("Enter the ntfs- draft folder name, not a path.");
        }
        Ok(Self(s.into()))
    }

    pub fn id(&self) -> &str {
        &self.0
    }

    pub fn export(&self) -> io::Result<PathBuf> {
        let (uid, _) = user_ids();
        if uid == 0 {
            return Err(io::Error::other("Run the Toolbox as a regular user."));
        }
        let home = user_home()?;
        let path = draft_root(&home, uid)?.join(self.id());
        restore_copy(&path, uid)
    }
}

fn restore_copy(path: &Path, owner: u32) -> io::Result<PathBuf> {
    owned_dir(path, owner, 0o077)?;
    let check: Checks = serde_json::from_slice(&read_plain(&path.join("checks.json"), 4096)?)
        .map_err(io::Error::other)?;
    let original = read_plain(&path.join("fstab.backup"), CAP)?;
    let draft = read_plain(&path.join("fstab.preview"), CAP + 4096)?;
    if check.original != fingerprint(&original) || check.draft != fingerprint(&draft) {
        return Err(io::Error::other(
            "A copied file has changed; refusing to reconstruct a rollback copy.",
        ));
    }
    new_file(path, "fstab.rollback", &original)?;
    Ok(path.join("fstab.rollback"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<Volume> {
        serde_json::from_str::<Devices>(r#"{"blockdevices":[{"name":"mmcblk0p1","type":"part","fstype":"ntfs","uuid":"A001000000000C02","label":"Game Card","partuuid":"7654-1234","mountpoint":null}]}"#)
            .unwrap().blockdevices
    }

    #[test]
    fn mounted_fuseblk_requires_the_matching_volume_and_mountpoint() {
        let v: Volume = serde_json::from_str(r#"{"name":"sda1","type":"part","fstype":"ntfs","uuid":"0123456789ABCDEF","label":"Game Disk","mountpoint":"/media/Game Disk","fsavail":1300}"#).unwrap();
        let row = r"37 0 8:1 / /media/Game\040Disk rw,nosuid - fuseblk /dev/sda1 rw";
        assert_eq!(v.mount_mode(row), Some("rw"));
        assert_eq!(
            v.mount_mode(&row.replace("rw,nosuid", "ro,nosuid")),
            Some("ro")
        );
        assert_eq!(v.mount_mode(&row.replace("sda1 rw", "sda1 ro")), Some("ro"));
        assert_eq!(v.mount_mode(&row.replace("sda1 ", "sda10 ")), None);
        assert_eq!(v.mount_mode(&row.replace("Game", "Other")), None);
        assert!(v.configured("UUID=0123456789abcdef /media/a ntfs-3g defaults 0 0"));
        assert!(v.configured(r"LABEL=Game\040Disk /media/a ntfs3 defaults 0 0"));
        assert!(!v.configured("# /dev/sda1 /disk ntfs rw\n/dev/sda10 /media/a ntfs rw"));
    }

    #[test]
    fn staged_backup_and_rollback_are_byte_exact_and_no_clobber() {
        let h = tempfile::tempdir().unwrap();
        let (uid, gid) = user_ids();
        let original = b"# sample without newline";
        let p = stage(h.path(), original, &fixture(), "A001000000000C02", uid, gid).unwrap();
        let id = p.file_name().unwrap().to_str().unwrap();
        assert!(Rollback::parse(id).is_ok());
        let candidate = fs::read_to_string(p.join("fstab.preview")).unwrap();
        assert!(candidate.ends_with(" 0 0\n"));
        assert!(candidate.contains("ntfs3 ro,nofail"));
        assert_eq!(fs::read(restore_copy(&p, uid).unwrap()).unwrap(), original);
        assert!(restore_copy(&p, uid).is_err());
    }

    #[test]
    fn rejects_ambiguous_mounted_existing_or_changed_copies() {
        let mut volumes = fixture();
        let tag = volumes[0].uuid().to_owned();
        for existing in [
            r#"LABEL=Game\040Card /mnt/a ntfs3 ro 0 0"#,
            r#"UUID="A001000000000C02" /mnt/a ntfs3 ro 0 0"#,
            "PARTUUID=7654-1234 /mnt/a ntfs3 ro 0 0",
        ] {
            assert!(proposed(existing.as_bytes(), &volumes, &tag, 1000, 1000).is_err());
        }
        let h = tempfile::tempdir().unwrap();
        let (uid, gid) = user_ids();
        let p = stage(h.path(), b"# original\n", &volumes, &tag, uid, gid).unwrap();
        fs::write(p.join("fstab.preview"), "changed").unwrap();
        assert!(restore_copy(&p, uid).is_err());
        assert!(!p.join("fstab.rollback").exists());
        volumes[0].mountpoint = Some("/mnt/game".to_owned());
        assert!(proposed(b"", &volumes, &tag, 1000, 1000).is_err());
    }
}
