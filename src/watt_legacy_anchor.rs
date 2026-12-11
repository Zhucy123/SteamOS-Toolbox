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
    der_sha256: String,
    device_and_inode: (u64, u64),
}

fn read_bytes(path: &Path, uid: u32, limit: u64) -> io::Result<(Vec<u8>, (u64, u64))> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != uid
        || m.nlink() != 1
        || m.mode() & 0o022 != 0
        || !(1..=limit).contains(&m.len())
    {
        return Err(bad(
            "Not an ordinary bounded certificate file owned by the expected account.",
        ));
    }
    let mut bytes = Vec::new();
    (&f).take(limit + 1).read_to_end(&mut bytes)?;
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
    Ok((bytes, (m.dev(), m.ino())))
}

fn read(path: &Path, uid: u32) -> io::Result<Snapshot> {
    let (bytes, device_and_inode) = read_bytes(path, uid, LIMIT)?;
    let (count, _, der) = parse_bundle(&bytes, None)?;
    if count != 1 {
        return Err(bad("Expected one legacy certificate."));
    }
    Ok(Snapshot {
        digest: format!("{:x}", Sha256::digest(&bytes)),
        der_sha256: der.ok_or_else(|| bad("Expected one legacy certificate."))?,
        device_and_inode,
    })
}
const BUNDLE_LIMIT: u64 = 8 * 1024 * 1024;
const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

fn digest_text(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn decode_certificate_body(body: &str) -> io::Result<Vec<u8>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let der = STANDARD
        .decode(body)
        .map_err(|_| bad("Malformed certificate base64."))?;
    // Require one minimally length-encoded top-level DER sequence, without
    // attempting to authenticate the certificate or interpret subject fields.
    let Some((&0x30, tail)) = der.split_first() else {
        return Err(bad("Expected one DER certificate sequence."));
    };
    let Some((&length, rest)) = tail.split_first() else {
        return Err(bad("Missing DER length."));
    };
    let (length, contents) = if length < 128 {
        (length as usize, rest)
    } else {
        let n = (length & 0x7f) as usize;
        if !matches!(n, 1 | 2) || rest.len() < n || rest[0] == 0 {
            return Err(bad("Invalid DER certificate length."));
        }
        let value = rest[..n]
            .iter()
            .fold(0_usize, |acc, b| (acc << 8) | *b as usize);
        if value < 128 {
            return Err(bad("Noncanonical DER certificate length."));
        }
        (value, &rest[n..])
    };
    if contents.len() != length || contents.first() != Some(&0x30) {
        return Err(bad("Invalid DER certificate sequence."));
    }
    Ok(der)
}

fn parse_bundle(data: &[u8], target: Option<&str>) -> io::Result<(usize, usize, Option<String>)> {
    let text = std::str::from_utf8(data).map_err(|_| bad("Expected a UTF-8 PEM file."))?;
    let mut body = None::<String>;
    let mut count = 0;
    let mut matches = 0;
    let mut first = None;
    for line in text.lines() {
        if line == BEGIN && body.is_none() {
            body = Some(String::new());
        } else if line == END && body.is_some() {
            let certificate = decode_certificate_body(&body.take().unwrap())?;
            let hash = format!("{:x}", Sha256::digest(certificate));
            if target == Some(hash.as_str()) {
                matches += 1;
            }
            count += 1;
            if count > 4096 {
                return Err(bad("PEM bundle exceeded 4096 entries."));
            }
            if count == 1 {
                first = Some(hash);
            }
        } else if let Some(encoded) = &mut body {
            if line.is_empty()
                || encoded.len().saturating_add(line.len()) as u64 > LIMIT
                || !line
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
            {
                return Err(bad("Unexpected line inside a PEM certificate."));
            }
            encoded.push_str(line);
        } else if !line.trim().is_empty() && !line.starts_with('#') {
            return Err(bad("Unexpected data outside a PEM certificate."));
        }
    }
    if body.is_some() || count == 0 {
        return Err(bad("Empty or truncated PEM bundle; result is unknown."));
    }
    Ok((count, matches, first))
}

/// Read only the extracted SteamOS/Arch TLS file, not the live p11-kit view,
/// browser stores or an arbitrary file supplied by the caller.
pub fn check_system_tls_bundle(target: &str) -> io::Result<(usize, usize)> {
    if !digest_text(target) {
        return Err(bad(
            "Pass the 64 lowercase hex digits of the certificate DER SHA-256.",
        ));
    }
    let root = system_ca_dir()?;
    let extracted = dir(&fd_path(&root).join("extracted"), 0, 0o022)?;
    scan_extracted(&extracted, 0, target)
}

fn scan_extracted(dir: &File, uid: u32, target: &str) -> io::Result<(usize, usize)> {
    let path = fd_path(dir).join("tls-ca-bundle.pem");
    let (data, _) = read_bytes(&path, uid, BUNDLE_LIMIT)?;
    let (total, hits, _) = parse_bundle(&data, Some(target))?;
    Ok((total, hits))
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
        Ok(m) => format!("{} (certificate DER SHA-256: {})", m.digest, m.der_sha256),
        Err(e) if e.kind() == io::ErrorKind::NotFound => "not found".into(),
        Err(_) => "not safely readable".into(),
    };
    let comparison = match (&local, &system) {
        (Ok(a), Ok(b)) if a.digest == b.digest => "The two readable files have identical bytes.",
        (Ok(_), Ok(_)) => "The byte hashes differ. Do not treat these as the same file.",
        _ => "No comparison possible.",
    };
    format!(
        "Legacy local Watt file SHA-256: {}\nLegacy fixed system anchor file SHA-256: {}\n{}\nThis is inventory only, not certificate provenance or effective trust. Bundles, p11-kit, browsers and hosts were not examined or modified. The DER hash is for the separate bundle check.",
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
        if operation != "park" || !digest_text(digest) {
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
    fn watt_generated_tls_bundle_finds_der_matches_after_the_source_is_gone() {
        let temp = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let pinned = dir(temp.path(), uid, 0o022).unwrap();
        let anchor_path = temp.path().join(FILENAME);
        let bundle = temp.path().join("tls-ca-bundle.pem");
        let original = include_str!("../tests/fixtures/watt-legacy-test-ca.pem");
        fs::write(&anchor_path, original).unwrap();
        // Compare independently with the OpenSSL DER fingerprint.
        let snapshot = read(&anchor_path, uid).unwrap();
        assert_eq!(
            snapshot.der_sha256,
            "a7e1de773c6a356b0211526eed7c7b125bd13babebd7409111b03ff8fc6c27ba"
        );
        assert_ne!(snapshot.der_sha256, snapshot.digest);
        let payload = original
            .lines()
            .skip(1)
            .take_while(|l| *l != END)
            .collect::<String>();
        let crlf = payload
            .as_bytes()
            .chunks(53)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join("\r\n");
        let text = format!("# Generated fixture\r\n{BEGIN}\r\n{crlf}\r\n{END}\r\n\r\n{original}");
        fs::remove_file(&anchor_path).unwrap();
        fs::write(&bundle, &text).unwrap();
        assert_eq!(
            scan_extracted(&pinned, uid, &snapshot.der_sha256).unwrap(),
            (2, 2)
        );
        assert_eq!(
            scan_extracted(&pinned, uid, &"0".repeat(64)).unwrap(),
            (2, 0)
        );
        assert_eq!(fs::read_to_string(&bundle).unwrap(), text);

        // A partially readable bundle cannot be reported as a negative.
        for broken in [
            format!("{original}\n{BEGIN}\n"),
            format!("{original}\nnot a PEM line"),
        ] {
            fs::write(&bundle, broken).unwrap();
            assert!(scan_extracted(&pinned, uid, &snapshot.der_sha256).is_err());
        }
        fs::remove_file(&bundle).unwrap();
        fs::write(&anchor_path, &text).unwrap();
        std::os::unix::fs::symlink(&anchor_path, &bundle).unwrap();
        assert!(scan_extracted(&pinned, uid, &snapshot.der_sha256).is_err());
    }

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
