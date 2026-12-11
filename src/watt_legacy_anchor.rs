//! Only withdraw the known legacy file. Never add trust or execute hooks.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const ROOT: &str = "/etc/ca-certificates";
const SOURCE: &str = "trust-source";
const ANCHORS: &str = "anchors";
const RETIRED: &str = ".steamos-toolbox-retired-watt";
const FILENAME: &str = "SteamTools.Certificate.crt";
const LOCAL: &str = ".local/share/Steam++/Plugins/Accelerator/SteamTools.Certificate.cer";
const LIMIT: u64 = 16_384;

fn bad(message: &str) -> io::Error {
    io::Error::other(message)
}

fn fd_path(dir: &File) -> PathBuf {
    Path::new("/proc/self/fd").join(dir.as_raw_fd().to_string())
}

fn dir(path: &Path, uid: u32, mask: u32) -> io::Result<File> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    let m = dir.metadata()?;
    if m.uid() != uid || m.mode() & mask != 0 {
        return Err(bad("Unsafe directory ownership or permissions."));
    }
    Ok(dir)
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    digest: String,
    device_and_inode: (u64, u64),
}

fn read(path: &Path, uid: u32) -> io::Result<Snapshot> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != uid
        || m.nlink() != 1
        || m.mode() & 0o022 != 0
        || !(1..=LIMIT).contains(&m.len())
    {
        return Err(bad(
            "Not an ordinary bounded certificate file owned by the expected account.",
        ));
    }
    let mut bytes = Vec::new();
    (&f).take(LIMIT + 1).read_to_end(&mut bytes)?;
    let after = f.metadata()?;
    if bytes.len() as u64 != m.len()
        || after.len() != m.len()
        || (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec())
            != (
                after.mtime(),
                after.mtime_nsec(),
                after.ctime(),
                after.ctime_nsec(),
            )
    {
        return Err(bad("File changed while reading."));
    }
    // The legacy installer copied exactly one PEM certificate. Check its
    // envelope only, without interpreting or authenticating the certificate.
    // Digest the ORIGINAL bytes, not an OpenSSL DER certificate fingerprint.
    let txt = std::str::from_utf8(&bytes).map_err(|_| bad("Not a text PEM envelope."))?;
    let mut lines = txt.lines();
    if lines.next() != Some("-----BEGIN CERTIFICATE-----")
        || lines.next_back() != Some("-----END CERTIFICATE-----")
        || !lines.clone().any(|line| !line.is_empty())
        || !lines.all(|line| {
            line.len() <= 76
                && line
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        })
    {
        return Err(bad("Expected a single certificate PEM envelope."));
    }
    Ok(Snapshot {
        digest: format!("{:x}", Sha256::digest(&bytes)),
        device_and_inode: (m.dev(), m.ino()),
    })
}

fn anchors(root: &File, uid: u32) -> io::Result<File> {
    let source = dir(&fd_path(root).join(SOURCE), uid, 0o022)?;
    dir(&fd_path(&source).join(ANCHORS), uid, 0o022)
}

/// Read fixed legacy locations and report byte hashes only. Absence of the
/// file is not absence from an extracted bundle or any other trust store.
pub fn inspect() -> String {
    let system = system_ca_dir()
        .and_then(|root| anchors(&root, 0))
        .and_then(|anchor| read(&fd_path(&anchor).join(FILENAME), 0));
    let local = (|| {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| bad("Absolute HOME required."))?;
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(bad("Inspect the local copy from an ordinary user session."));
        }
        let mut parent = dir(&home, uid, 0o022)?;
        for part in Path::new(LOCAL).parent().unwrap().components() {
            parent = dir(&fd_path(&parent).join(part.as_os_str()), uid, 0o022)?;
        }
        read(&fd_path(&parent).join("SteamTools.Certificate.cer"), uid)
    })();
    let show = |r: &io::Result<Snapshot>| match r {
        Ok(m) => m.digest.clone(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => "not found".into(),
        Err(_) => "not safely readable".into(),
    };
    let comparison = match (&local, &system) {
        (Ok(a), Ok(b)) if a.digest == b.digest => "The two readable files have identical bytes.",
        (Ok(_), Ok(_)) => "The byte hashes differ. Do not treat these as the same file.",
        _ => "No comparison possible.",
    };
    format!(
        "Legacy local Watt file SHA-256: {}\nLegacy fixed system anchor file SHA-256: {}\n{}\nThis is inventory only, not certificate provenance or effective trust. Bundles, p11-kit, browsers and hosts were not examined or modified.",
        show(&local),
        show(&system),
        comparison
    )
}

fn system_ca_dir() -> io::Result<File> {
    let etc = dir(Path::new("/etc"), 0, 0o022)?;
    dir(&fd_path(&etc).join("ca-certificates"), 0, 0o022)
}

pub struct Park(String);

impl Park {
    pub fn parse(args: &[String]) -> io::Result<Self> {
        let [operation, digest] = args else {
            return Err(bad("Use watt-legacy-anchor park FILE_SHA256 [--apply]."));
        };
        if operation != "park"
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(bad(
                "Pass the independently checked lowercase SHA-256 of the exact file bytes.",
            ));
        }
        Ok(Self(digest.clone()))
    }

    pub fn describe(&self) -> String {
        format!(
            "Park only the fixed legacy Watt anchor {ROOT}/{SOURCE}/{ANCHORS}/{FILENAME} if its exact file SHA-256 is {}. Do not refresh trust, remove duplicates, or modify hosts.",
            self.0
        )
    }

    pub fn apply(&self) -> io::Result<PathBuf> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(bad("Administrator privileges required."));
        }
        let root = system_ca_dir()?;
        park_in(&root, 0, &self.0)?;
        Ok(Path::new(ROOT).join(RETIRED).join(FILENAME))
    }
}

fn park_in(root: &File, uid: u32, expected: &str) -> io::Result<()> {
    let anchor = anchors(root, uid)?;
    if unsafe { libc::flock(anchor.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(bad("Another Toolbox anchor transaction is running."));
    }
    let input = fd_path(&anchor).join(FILENAME);
    let first = read(&input, uid)?;
    if first.digest != expected {
        return Err(bad(
            "The exact fixed anchor file hash did not match. Nothing was moved.",
        ));
    }
    let recovery = fd_path(root).join(RETIRED);
    match fs::DirBuilder::new().mode(0o700).create(&recovery) {
        Ok(()) => root.sync_all()?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let recovery = dir(&recovery, uid, 0o077)?;
    if recovery.metadata()?.dev() != anchor.metadata()?.dev() || read(&input, uid)? != first {
        return Err(bad(
            "The source changed or recovery is not on the same filesystem.",
        ));
    }
    let output = fd_path(&recovery).join(FILENAME);
    crate::safe_fs::rename_new(&input, &output)?;
    if !read(&output, uid).is_ok_and(|observed| observed == first)
        || recovery.sync_all().is_err()
        || anchor.sync_all().is_err()
    {
        return Err(bad(
            "The anchor was moved, but post-move verification or flush failed. Check the recovery directory; effective trust was not checked.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watt_legacy_anchor_parks_only_exact_bytes_and_never_overwrites() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let legacy = root.join(SOURCE).join(ANCHORS);
        fs::create_dir_all(&legacy).unwrap();
        let uid = unsafe { libc::geteuid() };
        let pins = dir(root, uid, 0o022).unwrap();
        let certificate = include_bytes!("../tests/fixtures/watt-legacy-test-ca.pem");
        let anchor = legacy.join(FILENAME);
        let untouched = legacy.join("Different.pem");
        let bundle = root.join("already-extracted.pem");
        fs::write(&untouched, certificate).unwrap();
        fs::write(&bundle, certificate).unwrap();
        let digest = format!("{:x}", Sha256::digest(certificate));
        std::os::unix::fs::symlink(&untouched, &anchor).unwrap();
        assert!(park_in(&pins, uid, &digest).is_err());
        fs::remove_file(&anchor).unwrap();
        fs::hard_link(&untouched, &anchor).unwrap();
        assert!(park_in(&pins, uid, &digest).is_err());
        fs::remove_file(&anchor).unwrap();
        fs::write(&anchor, certificate).unwrap();
        assert!(park_in(&pins, uid, &"0".repeat(64)).is_err());
        assert!(!root.join(RETIRED).exists());
        park_in(&pins, uid, &digest).unwrap();
        assert!(!anchor.exists());
        let recovery = root.join(RETIRED).join(FILENAME);
        assert_eq!(fs::read(&recovery).unwrap(), certificate);
        assert_eq!(fs::read(&untouched).unwrap(), certificate);
        assert_eq!(fs::read(&bundle).unwrap(), certificate);
        fs::write(&anchor, certificate).unwrap();
        assert!(park_in(&pins, uid, &digest).is_err());
        assert_eq!(fs::read(&anchor).unwrap(), certificate);
        assert_eq!(fs::read(&recovery).unwrap(), certificate);
    }
}
