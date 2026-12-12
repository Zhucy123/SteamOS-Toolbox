//! Verify a local release archive without extracting, executing or trusting
//! a key distributed with the package. No network, installer or trust store.
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub mod feed;
pub mod managed;
pub mod network;

const MANIFEST_LIMIT: u64 = 512;
const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;
const DOMAIN: &str = "SteamOS Toolbox release manifest v1";
const TARGET: &str = "linux-x86_64";

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    fn nibble(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    if s.len() != N * 2 {
        return None;
    }
    let mut bytes = [0; N];
    for (dst, pair) in bytes.iter_mut().zip(s.as_bytes().chunks_exact(2)) {
        *dst = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(bytes)
}

fn decimal(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) && (s == "0" || !s.starts_with('0')))
        .then(|| s.parse().ok())
        .flatten()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    core: [u64; 3],
    // On the same core version, stable follows every numbered beta.
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Beta(u64),
    Stable,
}

fn parse_version(s: &str) -> Option<Version> {
    let (core, phase) = match s.split_once("-beta.") {
        Some((core, beta)) => (core, Phase::Beta(decimal(beta).filter(|n| *n != 0)?)),
        None => (s, Phase::Stable),
    };
    let mut parts = core.split('.');
    let core = [
        decimal(parts.next()?)?,
        decimal(parts.next()?)?,
        decimal(parts.next()?)?,
    ];
    parts.next().is_none().then_some(Version { core, phase })
}

fn version(s: &str) -> bool {
    parse_version(s).is_some()
}

fn require_upgrade(current: &str, candidate: &str) -> io::Result<()> {
    let baseline = parse_version(current).ok_or_else(|| invalid("Unsupported current version."))?;
    let candidate =
        parse_version(candidate).ok_or_else(|| invalid("Unsupported update version."))?;
    if baseline.phase == Phase::Stable && candidate.phase != Phase::Stable {
        return Err(invalid(
            "A stable installation does not accept beta updates.",
        ));
    }
    if candidate <= baseline {
        return Err(invalid(
            "The signed update must be newer than the supplied signed current release.",
        ));
    }
    Ok(())
}

struct Manifest<'a> {
    version: &'a str,
    name: &'a str,
    bytes: u64,
    digest: [u8; 32],
}

fn parse(data: &[u8]) -> io::Result<Manifest<'_>> {
    const ERR: &str = "Release manifest is not in the canonical v1 format.";
    let text = std::str::from_utf8(data).map_err(|_| invalid(ERR))?;
    let mut lines = text.split('\n');
    if lines.next() != Some(DOMAIN) || lines.next() != Some("target=linux-x86_64") {
        return Err(invalid(ERR));
    }
    let mut field = |prefix: &str| {
        lines
            .next()
            .and_then(|row| row.strip_prefix(prefix))
            .ok_or_else(|| invalid(ERR))
    };
    let ver = field("version=")?;
    let name = field("archive=")?;
    let size = field("size=")?;
    let digest = hex(field("sha256=")?).ok_or_else(|| invalid(ERR))?;
    let bytes = decimal(size)
        .filter(|n| (1..=MAX_ARCHIVE).contains(n))
        .ok_or_else(|| invalid(ERR))?;
    if !version(ver)
        || name != format!("steamos-toolbox-{ver}-{TARGET}.tar.gz")
        || lines.next() != Some("")
        || lines.next().is_some()
    {
        return Err(invalid(ERR));
    }
    Ok(Manifest {
        version: ver,
        name,
        bytes,
        digest,
    })
}

fn regular(path: &Path, limit: u64) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let metadata = f.metadata()?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(invalid("Expected a size-bounded regular file."));
    }
    Ok(f)
}

fn small(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    regular(path, limit)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("Input exceeded its size limit."));
    }
    Ok(bytes)
}

#[derive(Debug)]
pub struct Verified {
    pub version: String,
    pub key_sha256: String,
    manifest_sha256: String,
}

fn verify_manifest_signature(
    data: &[u8],
    signature: &[u8],
    public_key: &str,
) -> io::Result<[u8; 32]> {
    let key = hex::<32>(public_key).ok_or_else(|| {
        invalid(
            "Pass the independently trusted 32-byte Ed25519 public key as 64 lowercase hex digits.",
        )
    })?;
    if signature.len() != 64
        || UnparsedPublicKey::new(&ED25519, key)
            .verify(data, signature)
            .is_err()
    {
        return Err(invalid(
            "Release signature does not match the supplied public key.",
        ));
    }
    Ok(key)
}

fn verify_inner(
    archive: &Path,
    manifest: &Path,
    sig: &Path,
    public_key: &str,
    snapshot: Option<&mut File>,
) -> io::Result<Verified> {
    let data = small(manifest, MANIFEST_LIMIT)?;
    let signature = small(sig, 64)?;
    verify_bytes(archive, &data, &signature, public_key, snapshot)
}

// Offline feeds use the authenticated manifest to resolve the archive. Never
// reopen the metadata between choosing that name and verifying its bytes.
fn verify_bytes(
    archive: &Path,
    data: &[u8],
    signature: &[u8],
    public_key: &str,
    mut snapshot: Option<&mut File>,
) -> io::Result<Verified> {
    let key = verify_manifest_signature(data, signature, public_key)?;
    let parsed = parse(data)?;
    if archive.file_name().and_then(|name| name.to_str()) != Some(parsed.name) {
        return Err(invalid("Archive name does not match the signed manifest."));
    }
    let file = regular(archive, parsed.bytes)?;
    let mut stream = file.take(parsed.bytes + 1);
    let mut digest = Sha256::new();
    let mut count = 0;
    let mut buffer = [0_u8; 65_536];
    loop {
        let length = stream.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        count += length as u64;
        digest.update(&buffer[..length]);
        if let Some(output) = &mut snapshot {
            output.write_all(&buffer[..length])?;
        }
    }
    if count != parsed.bytes || <[u8; 32]>::from(digest.finalize()) != parsed.digest {
        return Err(invalid(
            "Archive size or SHA-256 does not match the signed manifest.",
        ));
    }
    Ok(Verified {
        version: parsed.version.to_owned(),
        key_sha256: format!("{:x}", Sha256::digest(key)),
        manifest_sha256: format!("{:x}", Sha256::digest(data)),
    })
}

pub fn verify(
    archive: &Path,
    manifest: &Path,
    sig: &Path,
    public_key: &str,
) -> io::Result<Verified> {
    verify_inner(archive, manifest, sig, public_key, None)
}

/// Produce the exact bytes to sign. This does not establish provenance or
/// require any private key; the maintainer must review the input separately.
pub fn prepare_manifest(archive: &Path) -> io::Result<Vec<u8>> {
    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("A canonical Toolbox release archive name is required."))?;
    let ver = name
        .strip_prefix("steamos-toolbox-")
        .and_then(|s| s.strip_suffix("-linux-x86_64.tar.gz"))
        .filter(|s| version(s))
        .ok_or_else(|| invalid("A canonical Toolbox release archive name is required."))?;
    let mut source = regular(archive, MAX_ARCHIVE)?.take(MAX_ARCHIVE + 1);
    let mut snapshot = tempfile::tempfile()?;
    let mut digest = Sha256::new();
    let mut count = 0;
    let mut buf = [0; 65_536];
    loop {
        let n = source.read(&mut buf)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > MAX_ARCHIVE {
            return Err(invalid("Release archive exceeds its size limit."));
        }
        digest.update(&buf[..n]);
        snapshot.write_all(&buf[..n])?;
    }
    snapshot.rewind()?;
    inspect_archive(snapshot, ver, None)?;
    let manifest = format!(
        "{DOMAIN}\ntarget={TARGET}\nversion={ver}\narchive={name}\nsize={count}\nsha256={:x}\n",
        digest.finalize()
    )
    .into_bytes();
    parse(&manifest)?;
    Ok(manifest)
}

pub fn stage(
    archive: &Path,
    manifest: &Path,
    sig: &Path,
    public_key: &str,
    destination: &Path,
) -> io::Result<Verified> {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(invalid("Stage releases only as a regular user."));
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            invalid("Specify a new absolute destination with an existing private parent.")
        })?;
    let name = destination
        .file_name()
        .filter(|name| destination.ends_with(Path::new(name)))
        .ok_or_else(|| invalid("A new directory name is required."))?;
    if !destination.is_absolute() || parent.canonicalize()? != parent {
        return Err(invalid(
            "The destination parent must be an absolute canonical path.",
        ));
    }
    let pinned = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(parent)?;
    let meta = pinned.metadata()?;
    if meta.uid() != uid || meta.mode() & 0o022 != 0 {
        return Err(invalid(
            "The destination parent must be owned by you and not writable by others.",
        ));
    }
    let pinned_path = std::path::PathBuf::from(format!("/proc/self/fd/{}", pinned.as_raw_fd()));
    // Verify the exact bytes copied into a new unlinked file. Only that copy
    // is later read by the extractor, never a reopened input path.
    let scratch = tempfile::tempdir_in(&pinned_path)?;
    let mut snapshot = tempfile::tempfile_in(scratch.path())?;
    let verified = verify_inner(archive, manifest, sig, public_key, Some(&mut snapshot))?;
    snapshot.rewind()?;
    extract_binaries(snapshot, &verified.version, scratch.path())?;
    File::open(scratch.path())?.sync_all()?;
    crate::safe_fs::rename_new(scratch.path(), &pinned_path.join(name))?;
    let _ = scratch.keep();
    pinned.sync_all()?;
    Ok(verified)
}

/// Inputs to select a release under the same explicitly trusted key.
pub struct SignedRelease<'a> {
    pub archive: &'a Path,
    pub manifest: &'a Path,
    pub signature: &'a Path,
}

impl SignedRelease<'_> {
    fn unpack(&self, key: &str, dir: &Path) -> io::Result<Verified> {
        let mut snapshot = tempfile::tempfile_in(dir)?;
        let result = verify_inner(
            self.archive,
            self.manifest,
            self.signature,
            key,
            Some(&mut snapshot),
        )?;
        snapshot.rewind()?;
        extract_binaries(snapshot, &result.version, dir)?;
        Ok(result)
    }
}

/// Select only the desktop executable. Replacing it requires a fresh
/// publisher-signed copy of the package that is currently selected.
pub fn select(
    incoming: SignedRelease<'_>,
    current: Option<SignedRelease<'_>>,
    key: &str,
    directory: &Path,
) -> io::Result<Verified> {
    select_inner(incoming, current, key, directory, false, true)
}

/// Compare two authenticated packages under one explicit public key against
/// the selected desktop, then optionally install the newer desktop atomically.
pub fn upgrade(
    incoming: SignedRelease<'_>,
    current: SignedRelease<'_>,
    key: &str,
    directory: &Path,
    apply: bool,
) -> io::Result<Verified> {
    select_inner(incoming, Some(current), key, directory, true, apply)
}

const DESKTOP: &str = "steamos-toolbox";
const SELECTED: &str = "selected-steamos-toolbox";

fn private_directory(directory: &Path) -> io::Result<File> {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::geteuid() };
    if uid == 0 || !directory.is_absolute() || directory.canonicalize()? != directory {
        return Err(invalid(
            "Use release directories as a regular user in an absolute canonical private directory.",
        ));
    }
    let pinned = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)?;
    let meta = pinned.metadata()?;
    if meta.uid() != uid || meta.mode() & 0o7777 != 0o700 {
        return Err(invalid(
            "Selection directory must be owned by you, with permissions 0700.",
        ));
    }
    Ok(pinned)
}

fn pin_path(dir: &File) -> std::path::PathBuf {
    use std::os::fd::AsRawFd;
    format!("/proc/self/fd/{}", dir.as_raw_fd()).into()
}

fn open_selected(current_binary: &Path, selected: &Path) -> io::Result<File> {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::geteuid() };
    let fingerprint = |path: &Path| -> io::Result<(File, [u8; 32])> {
        const LIMIT: u64 = 64 * 1024 * 1024;
        let mut file = regular(path, LIMIT)?;
        let meta = file.metadata()?;
        if meta.uid() != uid || meta.mode() & 0o7777 != 0o500 || meta.nlink() != 1 {
            return Err(invalid(
                "Selected desktop has unexpected permissions or links.",
            ));
        }
        let mut hash = Sha256::new();
        let count = io::copy(&mut (&file).take(LIMIT + 1), &mut hash)?;
        let after = file.metadata()?;
        let state = |m: &std::fs::Metadata| {
            (
                m.uid(),
                m.mode(),
                m.nlink(),
                m.len(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        };
        if count > LIMIT || count != meta.len() || state(&meta) != state(&after) {
            return Err(invalid("Selected desktop changed during verification."));
        }
        file.rewind()?;
        Ok((file, hash.finalize().into()))
    };
    let (_, expected) = fingerprint(current_binary)?;
    let (verified, actual) = fingerprint(selected)?;
    if actual != expected {
        return Err(invalid(
            "Selected desktop does not match the verified current package; it was not replaced.",
        ));
    }
    Ok(verified)
}

fn check_selection(current_binary: &Path, selected: &Path) -> io::Result<()> {
    open_selected(current_binary, selected).map(drop)
}

/// Check the newest compatible filename in a private explicitly supplied
/// cache. Filenames are untrusted hints: a result requires bundle signature,
/// content digest, package structure, and matching authenticated selection.
pub fn check_cached_update(
    cache: &Path,
    current: SignedRelease<'_>,
    key: &str,
    selection: &Path,
) -> io::Result<Option<Verified>> {
    use std::os::fd::AsRawFd;
    let selected = private_directory(selection)?;
    if unsafe { libc::flock(selected.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Could not lock the selection directory for reading.",
        ));
    }
    let scratch = tempfile::tempdir()?;
    let baseline = current.unpack(key, scratch.path())?;
    check_selection(
        &scratch.path().join(DESKTOP),
        &pin_path(&selected).join(SELECTED),
    )?;

    scan_release_cache(cache, &baseline.version, key)
}

/// Called only after authenticating the exact current selection, with its
/// shared lock still held for the entire read.
fn scan_release_cache(
    cache: &Path,
    baseline_version: &str,
    key: &str,
) -> io::Result<Option<Verified>> {
    const MAX_ENTRIES: usize = 128;
    let cache = private_directory(cache)?;
    let cache_path = pin_path(&cache);
    let mut best = None;
    for (i, entry) in std::fs::read_dir(&cache_path)?.enumerate() {
        if i >= MAX_ENTRIES {
            return Err(invalid("Release cache exceeds 128 directory entries."));
        }
        let name = entry?.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(candidate) = name
            .strip_prefix("steamos-toolbox-")
            .and_then(|s| s.strip_suffix("-linux-x86_64.tar.gz"))
        else {
            continue;
        };
        if require_upgrade(baseline_version, candidate).is_err() {
            continue;
        }
        let number =
            parse_version(candidate).ok_or_else(|| invalid("Unsupported cached version."))?;
        if best.as_ref().is_none_or(|(highest, _)| number > *highest) {
            best = Some((number, name.to_owned()));
        }
    }
    let Some((_, name)) = best else {
        return Ok(None);
    };
    // Ignore loose files but refuse the greatest eligible name if its
    // companion files are missing, bad or changed. Do not silently fall back.
    let mut snapshot = tempfile::tempfile()?;
    let v = verify_inner(
        &cache_path.join(&name),
        &cache_path.join(format!("{name}.manifest")),
        &cache_path.join(format!("{name}.sig")),
        key,
        Some(&mut snapshot),
    )?;
    require_upgrade(baseline_version, &v.version)?;
    snapshot.rewind()?;
    inspect_archive(snapshot, &v.version, None)?;
    Ok(Some(v))
}

fn select_inner(
    incoming: SignedRelease<'_>,
    current: Option<SignedRelease<'_>>,
    key: &str,
    directory: &Path,
    upgrade: bool,
    apply: bool,
) -> io::Result<Verified> {
    use std::os::fd::AsRawFd;
    let pinned = private_directory(directory)?;
    if unsafe { libc::flock(pinned.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Could not exclusively lock the selection directory.",
        ));
    }
    let pinned_path = pin_path(&pinned);
    let selection = pinned_path.join(SELECTED);
    let staged = tempfile::tempdir_in(&pinned_path)?;
    let result = incoming.unpack(key, staged.path())?;
    let incoming_file = staged.path().join(DESKTOP);
    match current {
        None => crate::safe_fs::rename_new(&incoming_file, &selection)?,
        Some(current) => {
            let current_staged = tempfile::tempdir_in(&pinned_path)?;
            let baseline = current.unpack(key, current_staged.path())?;
            if upgrade {
                require_upgrade(&baseline.version, &result.version)?;
            }
            check_selection(&current_staged.path().join(DESKTOP), &selection)?;
            if apply {
                std::fs::rename(&incoming_file, &selection)?;
            }
        }
    }
    pinned.sync_all()?;
    Ok(result)
}

fn extract_binaries(snapshot: impl Read, version: &str, output: &Path) -> io::Result<()> {
    inspect_archive(snapshot, version, Some((output, Contents::Programs)))
}

#[derive(Clone, Copy, PartialEq)]
enum Contents {
    Desktop,
    Programs,
    Full,
}

const DOCUMENTS: [&str; 9] = [
    "README.md",
    "ROADMAP.md",
    "FEATURES.md",
    "PARITY.md",
    "COMPATIBILITY.md",
    "TEST-PLAN.md",
    "LICENSE",
    "licenses/LicenseRef-Slint-Royalty-free-2.0.md",
    "licenses/OFL-Toolbox-UI-SC.txt",
];
const ALIASES: [&str; 2] = ["steamdeck-toolbox", "clover-settings"];

fn inspect_archive(
    snapshot: impl Read,
    version: &str,
    output: Option<(&Path, Contents)>,
) -> io::Result<()> {
    use std::collections::HashSet;
    const BAD: &str = "Signed archive is not in the supported Toolbox release layout.";
    const MAX_PAYLOAD: u64 = 96 * 1024 * 1024;
    const PROGRAMS: [&str; 2] = ["steamos-toolbox", "steamos-toolbox-admin"];
    let root = format!("steamos-toolbox-{version}-{TARGET}");
    let prefix = format!("{root}/");
    let decoder =
        flate2::bufread::GzDecoder::new(BufReader::new(snapshot)).take(MAX_PAYLOAD + 1024 * 1024);
    let mut archive = tar::Archive::new(decoder);
    let mut seen = HashSet::new();
    let mut payload = 0;
    let full = output.and_then(|(dir, mode)| (mode == Contents::Full).then_some(dir));
    if let Some(dir) = full {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(dir.join("licenses"))?;
    }
    for (index, item) in archive.entries()?.raw(true).enumerate() {
        if index >= 40 {
            return Err(invalid(BAD));
        }
        let mut entry = item?;
        let kind = entry.header().entry_type();
        let bytes = entry.path_bytes().into_owned();
        let path = std::str::from_utf8(&bytes).map_err(|_| invalid(BAD))?;
        let path = if kind.is_dir() {
            path.strip_suffix('/').unwrap_or(path)
        } else {
            path
        };
        let size = entry.size();
        payload += size.min(MAX_PAYLOAD + 1);
        if payload > MAX_PAYLOAD || path.len() > 180 || !seen.insert(path.to_owned()) {
            return Err(invalid(BAD));
        }
        if path == root && kind.is_dir() && size == 0 {
            continue;
        }
        let member = path.strip_prefix(&prefix).ok_or_else(|| invalid(BAD))?;
        match member {
            name if PROGRAMS.contains(&name)
                && kind.is_file()
                && (20..=64 * 1024 * 1024).contains(&size) =>
            {
                let mut header = [0; 20];
                entry.read_exact(&mut header)?;
                // ELF64 little-endian, current ELF version, EM_X86_64.
                if &header[..7] != b"\x7fELF\x02\x01\x01" || header[18..20] != [0x3e, 0] {
                    return Err(invalid(BAD));
                }
                let copied = if let Some((output, contents)) = output
                    && (contents != Contents::Desktop || name == DESKTOP)
                {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o500)
                        .open(output.join(name))?;
                    file.write_all(&header)?;
                    let copied = io::copy(&mut entry, &mut file)?;
                    file.sync_all()?;
                    copied
                } else {
                    io::copy(&mut entry, &mut io::sink())?
                };
                if copied != size - 20 {
                    return Err(invalid(BAD));
                }
            }
            name if ALIASES.contains(&name)
                && kind.is_symlink()
                && size == 0
                && entry.link_name_bytes().as_deref() == Some(b"steamos-toolbox") => {}
            "licenses" if kind.is_dir() && size == 0 => {}
            name if DOCUMENTS.contains(&name) && kind.is_file() && size <= 1024 * 1024 => {
                if let Some(dir) = full {
                    let mut file = OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .mode(0o400)
                        .open(dir.join(name))?;
                    if size == 0 || io::copy(&mut entry, &mut file)? != size {
                        return Err(invalid(BAD));
                    }
                    file.sync_all()?;
                }
            }
            _ => return Err(invalid(BAD)),
        }
    }
    if !seen.contains(&root)
        || !PROGRAMS
            .iter()
            .all(|p| seen.contains(&format!("{prefix}{p}")))
    {
        return Err(invalid(BAD));
    }
    {
        // Every extraction must consume a complete gzip stream and reject bytes hidden
        // past the tar terminator. Tar already consumed the first zero block.
        let mut trailer = archive.into_inner();
        let mut buf = [0_u8; 4096];
        let mut count = 0;
        loop {
            let n = trailer.read(&mut buf)?;
            if n == 0 {
                break;
            }
            count += n;
            if buf[..n].iter().any(|byte| *byte != 0) {
                return Err(invalid(BAD));
            }
        }
        if count < 512
            || count % 512 != 0
            || trailer.limit() == 0
            || !trailer.into_inner().into_inner().fill_buf()?.is_empty()
        {
            return Err(invalid(BAD));
        }
    }
    if let Some(dir) = full {
        if !DOCUMENTS
            .iter()
            .chain(&ALIASES)
            .chain(["licenses"].iter())
            .all(|item| seen.contains(&format!("{prefix}{item}")))
        {
            return Err(invalid(
                "Full installation requires both desktop aliases, all documentation and licenses.",
            ));
        }
        // Create only fixed relative links after all file writes and checks.
        for alias in ALIASES {
            std::os::unix::fs::symlink(DESKTOP, dir.join(alias))?;
        }
        File::open(dir.join("licenses"))?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn upgrade_compares_numeric_versions_and_preserves_stable_channel() {
        for (old, new) in [
            ("0.2.0-beta.9", "0.2.0-beta.10"),
            ("0.2.0-beta.999", "0.2.0"),
            ("0.9.1", "0.10.0"),
            ("0.9.1-beta.5", "1.0.0-beta.1"),
        ] {
            assert!(require_upgrade(old, new).is_ok(), "{old} to {new}");
        }
        for (old, rejected) in [
            ("0.2.0-beta.10", "0.2.0-beta.9"),
            ("0.2.0", "0.2.0"),
            ("0.2.0", "0.1.9"),
            ("0.2.0", "1.0.0-beta.1"),
            ("0.2.0-beta.1", "0.2.0-beta.01"),
            ("0.2.0-beta.1", "0.2.0.1"),
            ("v0.2.0", "0.2.1"),
            ("0.2.0", "18446744073709551616.0.0"),
        ] {
            assert!(
                require_upgrade(old, rejected).is_err(),
                "{old} to {rejected}"
            );
        }
    }

    #[test]
    fn signature_binds_release_metadata_and_archive_exactly() {
        let root = tempfile::tempdir().unwrap();
        let name = "steamos-toolbox-0.2.0-beta.53-linux-x86_64.tar.gz";
        let archive = root.path().join(name);
        let manifest = root.path().join("manifest");
        let sig = root.path().join("signature");
        let data = b"not executable; test archive bytes";
        let signed = format!(
            "{DOMAIN}\ntarget={TARGET}\nversion=0.2.0-beta.53\narchive={name}\nsize={}\nsha256={:x}\n",
            data.len(),
            Sha256::digest(data)
        );
        let key = Ed25519KeyPair::from_seed_unchecked(&[61; 32]).unwrap();
        let public = |key: &Ed25519KeyPair| {
            key.public_key()
                .as_ref()
                .iter()
                .map(|c| format!("{c:02x}"))
                .collect::<String>()
        };
        let public_key = public(&key);
        fs::write(&archive, data).unwrap();
        fs::write(&manifest, &signed).unwrap();
        fs::write(&sig, key.sign(signed.as_bytes()).as_ref()).unwrap();
        assert_eq!(
            verify(&archive, &manifest, &sig, &public_key)
                .unwrap()
                .version,
            "0.2.0-beta.53"
        );
        assert!(
            verify(
                &archive,
                &manifest,
                &sig,
                &public(&Ed25519KeyPair::from_seed_unchecked(&[62; 32]).unwrap())
            )
            .is_err()
        );
        let other = root.path().join("alias").join(name);
        fs::create_dir(other.parent().unwrap()).unwrap();
        symlink(&archive, &other).unwrap();
        assert!(verify(&other, &manifest, &sig, &public_key).is_err());
        fs::write(
            &manifest,
            signed.replace("target=linux-x86_64", "target=linux-aarch64"),
        )
        .unwrap();
        assert!(verify(&archive, &manifest, &sig, &public_key).is_err());
        let wrong = format!("{signed}size=1\n");
        fs::write(&manifest, &wrong).unwrap();
        fs::write(&sig, key.sign(wrong.as_bytes()).as_ref()).unwrap();
        assert!(verify(&archive, &manifest, &sig, &public_key).is_err());
        fs::write(&manifest, &signed).unwrap();
        fs::write(&sig, key.sign(signed.as_bytes()).as_ref()).unwrap();
        fs::write(&archive, vec![0; data.len()]).unwrap();
        assert!(verify(&archive, &manifest, &sig, &public_key).is_err());
    }
}
