//! Allow only the vendor assets whose remote_binary entries already exist in
//! their pinned release ZIPs. No dependency URL is used, and no code is run.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Debug)]
pub(super) struct Release {
    pub folder: &'static str,
    pub name: &'static str,
    pub package: &'static str,
    pub version: &'static str,
    pub sha: &'static str,
    pub size: u64,
    files: usize,
}

pub(super) fn get(key: &str) -> Option<&'static Release> {
    match key {
        "lsfg" => Some(&Release {
            folder: "Decky LSFG-VK",
            name: "Decky LSFG-VK",
            package: "decky-lsfg-vk",
            version: "0.14.4",
            sha: "a2187926dfb53e1813fa786d6e12a1d078638aa27153061389b755806e97338f",
            size: 5_322_847,
            files: 1,
        }),
        "framegen" => Some(&Release {
            folder: "Decky-Framegen",
            name: "Decky-Framegen",
            package: "decky-framegen",
            version: "0.17",
            sha: "3300b617e3d979b483d03f995c75c829d6d54beaa4ac8dfae300c2560e4fc60f",
            size: 199_550_246,
            files: 7,
        }),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    remote_binary_bundling: bool,
    remote_binary: Vec<Bundled>,
}

#[derive(Deserialize)]
struct Bundled {
    name: String,
    sha256hash: String,
}

fn invalid() -> io::Error {
    io::Error::other("Pinned Decky package version or bundled binary evidence is invalid.")
}

pub(super) fn verify(dir: &Path, release: &Release) -> io::Result<()> {
    let package = read_bounded(&dir.join("package.json"), 65_536)?;
    let package: Package = serde_json::from_slice(&package).map_err(io::Error::other)?;
    if package.name != release.package
        || package.version != release.version
        || !package.remote_binary_bundling
        || package.remote_binary.len() != release.files
    {
        return Err(invalid());
    }
    let bin = dir.join("bin");
    if !fs::symlink_metadata(&bin)?.is_dir() {
        return Err(invalid());
    }
    let mut seen = HashSet::new();
    for item in package.remote_binary {
        if item.name.len() > 150
            || !item
                .name
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric())
            || !item
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || !seen.insert(item.name.to_ascii_lowercase())
            || item.sha256hash.len() != 64
            || !item.sha256hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        const MAX_COMPONENT: u64 = 96 * 1024 * 1024;
        let mut file = open_bounded(&bin.join(&item.name), MAX_COMPONENT)?;
        let mut hash = Sha256::new();
        let length = io::copy(&mut (&mut file).take(MAX_COMPONENT + 1), &mut hash)?;
        if length == 0
            || length > MAX_COMPONENT
            || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&item.sha256hash)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn open_bounded(path: &Path, maximum: u64) -> io::Result<fs::File> {
    let open = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = open.metadata()?;
    if !m.is_file() || m.len() > maximum {
        return Err(invalid());
    }
    Ok(open)
}

fn read_bounded(path: &Path, maximum: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_bounded(path, maximum)?
        .take(maximum + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum {
        return Err(invalid());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_local_bundle_and_never_fetches_manifest_urls() {
        let stage = tempfile::tempdir().unwrap();
        let dir = stage.path();
        let bin = dir.join("bin");
        fs::create_dir(&bin).unwrap();
        let file = bin.join("component.tar.xz");
        let desired = b"fixture-only";
        let sha = format!("{:x}", Sha256::digest(desired));
        let pkg = dir.join("package.json");
        let manifest = |name: &str| {
            serde_json::json!({
                "name": "decky-lsfg-vk", "version": "0.14.4",
                "remote_binary_bundling": true,
                "remote_binary": [{ "name": name, "sha256hash": sha, "url": "https://must-not-be-opened.invalid/" }]
            })
        };
        fs::write(&pkg, manifest("component.tar.xz").to_string()).unwrap();
        let release = get("lsfg").unwrap();
        assert!(verify(dir, release).is_err());
        fs::write(&file, desired).unwrap();
        assert!(verify(dir, release).is_ok());
        assert!(verify(dir, get("framegen").unwrap()).is_err());
        fs::write(&file, b"wrong").unwrap();
        assert!(verify(dir, release).is_err());
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&pkg, &file).unwrap();
        assert!(verify(dir, release).is_err());
        fs::write(&pkg, manifest("../component.tar.xz").to_string()).unwrap();
        assert!(verify(dir, release).is_err());
    }
}
