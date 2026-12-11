//! Stage the x86-64 UEFI portion of a pinned upstream archive. This is not a
//! Clover backup, is not an unconstrained ZIP extractor, and never opens an ESP.
use super::{drafts, file, release::official_loader, snapshot};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Cursor, Read},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const NAME: &str = "CloverV2-5176.zip";
const LEN: u64 = 9_558_578;
const SHA: &str = "bb1949365a3d169ae416603bbba222e509a02509144fad46b2cfe03c39da7036";
const URL: &str =
    "https://github.com/CloverHackyColor/CloverBootloader/releases/download/5176/CloverV2-5176.zip";
pub(super) const CANDIDATE_PREFIX: &str = "clover-vendor-";
// Exact SHA-512 over the sorted snapshot entries from the pinned archive
// whitelist plus the fixed, menu-only config. Rechecked independently of the receipt.
pub(super) const CANDIDATE_DIGEST: &str = "c6e4e9a405d8c53069b8d4edad244775a2f50f94f81346d94360b21c9329350638f854470d1542dda4c82b9ae65c28ec3bf9181507881e1c6612ccb303f1c547";
const ROOT: &str = "CloverV2/EFI/CLOVER/";
const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_TOTAL: u64 = 24 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Clover 5176 ZIP or its UEFI payload does not match the pinned upstream archive.",
    )
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn parse(value: &str) -> Result<PathBuf, &'static str> {
    let p = Path::new(value);
    if !p.is_absolute()
        || p.file_name().and_then(|n| n.to_str()) != Some(NAME)
        || value.len() > 4096
        || value.chars().any(char::is_control)
        || p.components().any(|c| c == std::path::Component::ParentDir)
    {
        return Err("Use the absolute path to the official CloverV2-5176.zip file.");
    }
    Ok(p.to_owned())
}

fn allowed(path: &str) -> bool {
    matches!(path, "CLOVERX64.efi" | "config-sample.plist")
        || ["drivers/UEFI/", "drivers/off/UEFI/", "themes/"]
            .iter()
            .any(|prefix| path.starts_with(prefix))
}

fn valid_path(s: &str) -> bool {
    s.len() <= 240
        && s.split('/').count() <= 10
        && s.split('/').all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && !p.ends_with('.')
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
        })
}

fn payload(bytes: &[u8]) -> io::Result<BTreeMap<String, Vec<u8>>> {
    // Authenticate the exact byte buffer before passing any content to ZIP.
    if bytes.len() as u64 != LEN || hash(bytes) != SHA {
        return Err(invalid());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(io::Error::other)?;
    if zip.len() > 4096 {
        return Err(invalid());
    }
    let mut selected = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut total = 0;
    for i in 0..zip.len() {
        let member = zip.by_index(i).map_err(io::Error::other)?;
        let Some(path) = member.name_raw().strip_prefix(ROOT.as_bytes()) else {
            continue;
        };
        let path = std::str::from_utf8(path).map_err(|_| invalid())?;
        if member.is_dir() || !allowed(path) {
            continue;
        }
        let path = path.to_owned();
        let size = member.size();
        total += size.min(MAX_TOTAL + 1);
        if !valid_path(&path)
            || !names.insert(path.to_ascii_lowercase())
            || !member.is_file()
            || member.is_symlink()
            || size > MAX_FILE
            || total > MAX_TOTAL
        {
            return Err(invalid());
        }
        let mut file = Vec::with_capacity(size as usize);
        member.take(size + 1).read_to_end(&mut file)?;
        if file.len() as u64 != size {
            return Err(invalid());
        }
        selected.insert(path, file);
    }
    if !selected
        .get("CLOVERX64.efi")
        .is_some_and(|b| official_loader(b))
        || !selected.contains_key("config-sample.plist")
        || !selected.contains_key("drivers/UEFI/FSInject.efi")
        || !selected.contains_key("themes/embedded/theme.plist")
    {
        return Err(invalid());
    }
    Ok(selected)
}

pub(super) fn stage(
    path: &Path,
    home: &Path,
    uid: u32,
    candidate: bool,
    prefs: Option<&super::vendor_preferences::Preferences>,
) -> io::Result<PathBuf> {
    let input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let meta = input.metadata()?;
    if !meta.is_file() || meta.len() != LEN || path.canonicalize()? != path {
        return Err(invalid());
    }
    let mut archive = Vec::with_capacity(LEN as usize);
    input.take(LEN + 1).read_to_end(&mut archive)?;
    let tree = payload(&archive)?;
    let menu = prefs
        .map(|p| p.render(|name| tree.contains_key(name)))
        .transpose()?;
    let root = drafts(home, uid)?;
    let work = tempfile::Builder::new()
        .prefix(".clover-upstream-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&root)?;
    let efi = work.path().join("EFI");
    let base = efi.join("CLOVER");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&base)?;
    let mut directories = BTreeSet::from([base.clone(), efi]);
    let mut files = BTreeMap::new();
    for (name, bytes) in tree {
        let target = base.join(&name);
        let parent = target.parent().ok_or_else(invalid)?;
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        for ancestor in parent.ancestors().take_while(|p| *p != &base) {
            directories.insert(ancestor.to_owned());
        }
        file(
            parent,
            target
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(invalid)?,
            &bytes,
        )?;
        files.insert(name, hash(&bytes));
    }
    for dir in directories.iter().rev() {
        snapshot::open_dir(dir)?.sync_all()?;
    }
    if candidate {
        // Never use the upstream sample, custom loaders or the old whole plist.
        file(
            &base,
            "config.plist",
            menu.as_deref().unwrap_or(super::release::VM_CONFIG),
        )?;
        let candidate = snapshot::open_dir(&base)?;
        candidate.sync_all()?;
        if snapshot::vendor_digest(&candidate)? != CANDIDATE_DIGEST {
            return Err(invalid());
        }
        return snapshot::save_vendor_candidate(&candidate, &root);
    }
    let receipt = serde_json::json!({
        "release": "5176", "source": URL, "archive_sha256": SHA, "files_sha256": files,
    });
    file(
        work.path(),
        "clover-upstream-v1.json",
        &serde_json::to_vec_pretty(&receipt).map_err(io::Error::other)?,
    )?;
    snapshot::open_dir(work.path())?.sync_all()?;
    snapshot::publish(work, &root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_admits_only_selected_uefi_tree_paths() {
        for path in [
            "CLOVERX64.efi",
            "config-sample.plist",
            "drivers/UEFI/FSInject.efi",
            "drivers/off/UEFI/FileSystem/Fat.efi",
            "themes/embedded/theme.plist",
        ] {
            assert!(valid_path(path) && allowed(path));
        }
        for path in [
            "config.plist",
            "tools/Shell64.efi",
            "drivers/BIOS/XhciDxe.efi",
            "kexts/Other/Some.kext",
            "OEM/config.plist",
            "drivers/off/BIOS/Fat.efi",
        ] {
            assert!(!allowed(path));
        }
        for path in [
            "../EFI",
            "drivers//a",
            "drivers/UEFI/../a",
            "/a",
            "a:stream",
            "a.",
        ] {
            assert!(!valid_path(path));
        }
        assert!(payload(&vec![0; LEN as usize]).is_err());
        assert!(parse("CloverV2-5176.zip").is_err());
        assert!(parse("/tmp/../tmp/CloverV2-5176.zip").is_err());
    }
}
