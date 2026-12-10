//! Copy key Clover files from a standard mounted VFAT path, never writing boot state.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const STANDARD: [&str; 4] = ["/esp", "/efi", "/boot/efi", "/boot"];
const KEY_FILES: [(&str, u64); 2] = [
    ("CLOVERX64.efi", 32 * 1024 * 1024),
    ("config.plist", 2 * 1024 * 1024),
];
const DRAFTS: &str = ".steamos-toolbox-drafts";
const MOUNTINFO: &str = "/proc/self/mountinfo";

#[derive(Debug)]
pub struct Status {
    pub mount: &'static str,
    pub readable: bool,
    pub config: bool,
    pub loader: bool,
}

fn mounted_vfat(text: &str, mount: &str) -> bool {
    text.lines().any(|line| {
        let Some((left, right)) = line.split_once(" - ") else {
            return false;
        };
        left.split_ascii_whitespace().nth(4) == Some(mount)
            && right.split_ascii_whitespace().next() == Some("vfat")
        // All four accepted paths are literal ASCII and require no mountinfo unescaping.
    })
}

/// Follow neither case aliases nor symbolic links. On VFAT names are case insensitive,
/// while Linux test directories may contain conflicting aliases.
fn child(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let mut found = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
        {
            if found.is_some() || entry.file_type()?.is_symlink() {
                return Err(io::Error::other("Ambiguous or linked Clover entry."));
            }
            found = Some(entry.path());
        }
    }
    found.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("Missing Clover entry: {name}"),
        )
    })
}

fn tree(root: &Path) -> io::Result<PathBuf> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(io::Error::other("Not a real mount directory."));
    }
    let efi = child(root, "EFI")?;
    if !fs::symlink_metadata(&efi)?.is_dir() {
        return Err(io::Error::other("Not a real EFI directory."));
    }
    let clover = child(&efi, "CLOVER")?;
    if !fs::symlink_metadata(&clover)?.is_dir() {
        return Err(io::Error::other("Not a real Clover directory."));
    }
    Ok(clover)
}

fn accepted_mount(text: &str, mount: &'static str) -> io::Result<PathBuf> {
    let path = PathBuf::from(mount);
    if !mounted_vfat(text, mount) || path.canonicalize()? != path {
        return Err(io::Error::other(
            "Not a mounted VFAT filesystem at that exact standard path.",
        ));
    }
    Ok(path)
}

pub fn inspect() -> io::Result<Vec<Status>> {
    let text = fs::read_to_string(MOUNTINFO)?;
    let mut result = Vec::new();
    for mount in STANDARD {
        if !mounted_vfat(&text, mount) {
            continue;
        }
        let dir = accepted_mount(&text, mount).and_then(|p| tree(&p));
        result.push(Status {
            mount,
            readable: dir.is_ok(),
            loader: dir.as_ref().is_ok_and(|p| {
                child(p, KEY_FILES[0].0)
                    .is_ok_and(|f| fs::symlink_metadata(f).is_ok_and(|m| m.is_file()))
            }),
            config: dir.as_ref().is_ok_and(|p| {
                child(p, KEY_FILES[1].0)
                    .is_ok_and(|f| fs::symlink_metadata(f).is_ok_and(|m| m.is_file()))
            }),
        });
    }
    Ok(result)
}

fn plain(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.len() > cap {
        return Err(io::Error::other("Expected a bounded regular Clover file."));
    }
    let mut result = Vec::new();
    f.take(cap + 1).read_to_end(&mut result)?;
    if result.len() as u64 > cap {
        return Err(io::Error::other("Clover file too large."));
    }
    Ok(result)
}

fn content(dir: &Path) -> io::Result<[Vec<u8>; 2]> {
    let [a, b] = KEY_FILES;
    Ok([
        plain(&child(dir, a.0)?, a.1)?,
        plain(&child(dir, b.0)?, b.1)?,
    ])
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    stage.write_all(bytes)?;
    stage.as_file().sync_all()?;
    stage
        .persist_noclobber(dir.join(name))
        .map_err(|e| e.error)?;
    Ok(())
}

fn input_home() -> io::Result<(PathBuf, u32)> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(io::Error::other("Run the Toolbox as a regular user."));
    }
    let path = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Absolute HOME required."))?
        .canonicalize()?;
    Ok((path, uid))
}

fn private(path: &Path, uid: u32, mask: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & mask != 0 {
        return Err(io::Error::other(
            "Expected a real, private user-owned directory.",
        ));
    }
    Ok(())
}

fn drafts(home: &Path, uid: u32) -> io::Result<PathBuf> {
    private(home, uid, 0o022)?;
    let path = home.join(DRAFTS);
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    private(&path, uid, 0o077)?;
    Ok(path)
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Digests {
    files: [String; 2],
}
fn digests(data: &[Vec<u8>; 2]) -> Digests {
    Digests {
        files: data.each_ref().map(|d| format!("{:x}", Sha512::digest(d))),
    }
}

fn backup_tree(src: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    let data = content(&tree(src)?)?;
    let root = drafts(home, uid)?;
    let tmp = tempfile::Builder::new()
        .prefix("clover-")
        .tempdir_in(root)?;
    let path = tmp.path();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    for ((name, _), bytes) in KEY_FILES.into_iter().zip(&data) {
        file(path, name, bytes)?;
    }
    let manifest = serde_json::to_vec(&digests(&data)).map_err(io::Error::other)?;
    file(path, "checks.json", &manifest)?;
    Ok(tmp.keep())
}

fn rehearse_copy(source: &Path, home: &Path, uid: u32) -> io::Result<PathBuf> {
    private(source, uid, 0o077)?;
    let expected = serde_json::from_slice::<Digests>(&plain(&source.join("checks.json"), 4096)?)
        .map_err(io::Error::other)?;
    let data = content(source)?;
    if digests(&data) != expected {
        return Err(io::Error::other("Clover backup hash mismatch."));
    }
    let root = drafts(home, uid)?;
    let tmp = tempfile::Builder::new()
        .prefix("clover-rehearsal-")
        .tempdir_in(root)?;
    let path = tmp.path();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    for ((name, _), bytes) in KEY_FILES.into_iter().zip(&data) {
        file(path, name, bytes)?;
    }
    if digests(&content(path)?) != expected {
        return Err(io::Error::other("Rehearsal did not match the backup."));
    }
    Ok(tmp.keep())
}

#[derive(Clone, Debug)]
pub enum Request {
    Backup(&'static str),
    Rehearse(String),
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        match op {
            "clover-backup" => STANDARD
                .into_iter()
                .find(|&p| p == target)
                .map(Self::Backup)
                .ok_or("Use a standard mounted path: /esp, /efi, /boot/efi or /boot."),
            "clover-rehearse" => {
                let suffix = target
                    .strip_prefix("clover-")
                    .ok_or("Use a clover- backup folder name.")?;
                if !(5..=24).contains(&suffix.len())
                    || !suffix.bytes().all(|c| c.is_ascii_alphanumeric())
                {
                    return Err("Use a clover- backup folder name, not a path.");
                }
                Ok(Self::Rehearse(target.to_owned()))
            }
            _ => Err("Unknown Clover operation."),
        }
    }

    pub fn describe(&self, en: bool) -> String {
        match (self, en) {
            (Self::Backup(m), true) => format!(
                "Read only config.plist and CLOVERX64.efi from the Clover directory at {m}, if it is a mounted VFAT filesystem. Save privately with SHA-512 checks. This is not a full EFI backup."
            ),
            (Self::Backup(m), false) => format!(
                "只从 {m} 已挂载的 VFAT 上读取 Clover 的 config.plist 和 CLOVERX64.efi，保存私有副本和 SHA-512 校验。不是完整 EFI 备份。"
            ),
            (Self::Rehearse(id), true) => format!(
                "Verify {id} and reconstruct two files in a new private rehearsal directory. Do not write to EFI or NVRAM."
            ),
            (Self::Rehearse(id), false) => {
                format!("校验 {id} 并把两个文件恢复到新的私有演练目录。不写入 EFI 或 NVRAM。")
            }
        }
    }

    pub fn execute(&self) -> io::Result<PathBuf> {
        let (home, uid) = input_home()?;
        match self {
            Self::Backup(m) => {
                let path = accepted_mount(&fs::read_to_string(MOUNTINFO)?, m)?;
                backup_tree(&path, &home, uid)
            }
            Self::Rehearse(id) => rehearse_copy(&drafts(&home, uid)?.join(id), &home, uid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn mount_type_and_path_are_exact_and_arbitrary_paths_rejected() {
        let text = "2 1 7:1 / /esp rw - vfat /dev/a rw\n3 1 7:2 / /efi rw - ext4 /dev/b rw\n";
        assert!(mounted_vfat(text, "/esp"));
        assert!(!mounted_vfat(text, "/efi"));
        assert!(!mounted_vfat(text, "/es"));
        assert!(Request::parse("clover-backup", "/tmp/x").is_err());
        assert!(Request::parse("clover-rehearse", "clover-../x").is_err());
    }

    #[test]
    fn backup_and_rehearsal_preserve_bytes_and_refuse_tamper_or_links() {
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("efi/clover");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("cloverx64.efi"), b"MZ\0demo").unwrap();
        fs::write(path.join("config.plist"), b"<plist/>").unwrap();
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let backup = backup_tree(source.path(), home.path(), uid).unwrap();
        let rest = rehearse_copy(&backup, home.path(), uid).unwrap();
        assert_eq!(fs::read(rest.join("CLOVERX64.efi")).unwrap(), b"MZ\0demo");
        assert_eq!(fs::read(rest.join("config.plist")).unwrap(), b"<plist/>");
        fs::write(backup.join("config.plist"), b"<edited/>").unwrap();
        assert!(rehearse_copy(&backup, home.path(), uid).is_err());
        fs::remove_file(path.join("config.plist")).unwrap();
        symlink(rest.join("config.plist"), path.join("config.plist")).unwrap();
        assert!(backup_tree(source.path(), home.path(), uid).is_err());
    }
}
