//! Native Steam GE-Proton installs. No shell, external decompressor, or sudo.
use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, BufReader, Read, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const REPO: &str = "https://github.com/GloriousEggroll/proton-ge-custom/releases/download/";
const API: &str = "https://api.github.com/repos/GloriousEggroll/proton-ge-custom/releases/";
const MAX_DOWNLOAD: u64 = 2 * 1024 * 1024 * 1024;
const MAX_UNPACKED: u64 = 6 * 1024 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
const MARKER: &str = ".steamos-toolbox-managed";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

fn version(s: &str) -> bool {
    s.strip_prefix("GE-Proton").is_some_and(|rest| {
        s.len() <= 64
            && rest.starts_with(|c: char| c.is_ascii_digit())
            && rest
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    })
}

fn select(release: &Release) -> Result<(&Asset, &Asset)> {
    let tag = &release.tag_name;
    if !version(tag) {
        return Err("Unexpected upstream release tag.".into());
    }
    for stem in [format!("{tag}-x86_64"), tag.to_owned()] {
        let wanted = |suffix: &str| {
            let name = format!("{stem}.{suffix}");
            let url = format!("{REPO}{tag}/{name}");
            release
                .assets
                .iter()
                .find(|a| a.name == name && a.browser_download_url == url)
        };
        if let (Some(tar), Some(sum)) = (wanted("tar.gz"), wanted("sha512sum")) {
            if (1..=MAX_DOWNLOAD).contains(&tar.size) && (1..=4096).contains(&sum.size) {
                return Ok((tar, sum));
            }
        }
    }
    Err("No matching x86_64 archive and SHA-512 file found on the official release.".into())
}

fn checksum(text: &str, asset: &str) -> Result<String> {
    let mut fields = text.split_whitespace();
    let hash = fields.next().ok_or("Missing SHA-512 hash.")?;
    let file = fields
        .next()
        .ok_or("Missing checksum filename.")?
        .trim_start_matches('*');
    if hash.len() != 128
        || !hash.bytes().all(|c| c.is_ascii_hexdigit())
        || file != asset
        || fields.next().is_some()
    {
        return Err("Invalid checksum file for this release asset.".into());
    }
    Ok(hash.to_ascii_lowercase())
}

pub fn native_root() -> Result<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME").ok_or("HOME is missing.")?).canonicalize()?;
    for candidate in [
        home.join(".local/share/Steam"),
        home.join(".steam/root"),
        home.join(".steam/steam"),
    ] {
        if let Ok(real) = candidate.canonicalize()
            && real.starts_with(&home)
            && real != home
            && real.join("steamapps").is_dir()
        {
            return Ok(real);
        }
    }
    Err(
        "Native Steam installation was not found under HOME. Steam Flatpak is not supported here."
            .into(),
    )
}

fn directory(root: &Path, create: bool) -> Result<PathBuf> {
    let path = root.join("compatibilitytools.d");
    if create {
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !fs::symlink_metadata(&path)?.is_dir() {
        return Err("compatibilitytools.d is not a real directory.".into());
    }
    Ok(path)
}

pub fn installed() -> Result<Vec<(String, bool)>> {
    let root = native_root()?;
    let dir = match directory(&root, false) {
        Ok(path) => path,
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            return Ok(vec![]);
        }
        Err(e) => return Err(e),
    };
    let mut versions = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if version(&name) && entry.file_type()?.is_dir() {
            versions.push((name, managed(&entry.path())));
        }
    }
    versions.sort_unstable();
    Ok(versions)
}

fn managed(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
        && fs::symlink_metadata(path.join(MARKER)).is_ok_and(|m| m.is_file())
}

fn cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err("Cancelled before commit.".into())
    } else {
        Ok(())
    }
}

fn bounded<R: Read>(reader: R, size: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > size {
        return Err("Response too large.".into());
    }
    Ok(bytes)
}

fn download(
    agent: &ureq::Agent,
    asset: &Asset,
    target: &Path,
    expected: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut response = agent.get(&asset.browser_download_url).call()?;
    let mut reader = response.body_mut().as_reader().take(asset.size + 1);
    let mut file = fs::File::create(target)?;
    let mut hash = Sha512::new();
    let mut actual = 0;
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        cancelled(cancel)?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        actual += n as u64;
        if actual > asset.size {
            return Err("Archive exceeds published size.".into());
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    if actual != asset.size || format!("{:x}", hash.finalize()) != expected {
        return Err("Archive SHA-512 or size does not match the official release.".into());
    }
    Ok(())
}

/// Join a relative symlink target lexically, rejecting attempts to leave its release root.
fn confined_link(entry: &Path, target: &Path) -> bool {
    let mut depth = entry.components().count().saturating_sub(1);
    for c in target.components() {
        match c {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 1 => depth -= 1,
            _ => return false,
        }
    }
    depth >= 1
}

fn extract(
    input: impl Read,
    stage: &Path,
    tag: &str,
    stem: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let mut archive = tar::Archive::new(GzDecoder::new(BufReader::new(input)));
    let mut paths = HashSet::new();
    let mut links = Vec::new();
    let mut top: Option<PathBuf> = None;
    let mut bytes = 0u64;
    for (i, item) in archive.entries()?.enumerate() {
        cancelled(cancel)?;
        if i >= MAX_FILES {
            return Err("Too many archive entries.".into());
        }
        let mut entry = item?;
        let path = entry.path()?.into_owned();
        let mut parts = path.components();
        let Some(Component::Normal(root)) = parts.next() else {
            return Err("Unexpected path in release archive.".into());
        };
        let current = Path::new(root);
        if (current != Path::new(tag) && current != Path::new(stem))
            || !parts.all(|c| matches!(c, Component::Normal(_)))
        {
            return Err("Unexpected path outside the release directory.".into());
        }
        if top.as_deref().is_some_and(|t| t != current) {
            return Err("Archive has more than one release directory.".into());
        }
        top = Some(current.to_owned());
        if !paths.insert(path.clone()) || path.file_name().is_some_and(|n| n == MARKER) {
            return Err("Duplicate or reserved archive path.".into());
        }
        let ty = entry.header().entry_type();
        let dest = stage.join(&path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if ty.is_dir() {
            fs::create_dir_all(dest)?;
        } else if ty.is_file() || ty.is_gnu_sparse() {
            bytes = bytes
                .checked_add(entry.size())
                .ok_or("Invalid archive size.")?;
            if bytes > MAX_UNPACKED {
                return Err("Unpacked archive is too large.".into());
            }
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&dest)?;
            io::copy(&mut entry, &mut file)?;
            // Keep executable bits but strip setuid, setgid, sticky and world-write.
            file.set_permissions(fs::Permissions::from_mode(entry.header().mode()? & 0o755))?;
        } else if ty.is_symlink() || ty.is_hard_link() {
            let target = entry
                .link_name()?
                .ok_or("Missing archive link target.")?
                .into_owned();
            if ty.is_symlink() {
                if !confined_link(&path, &target) {
                    return Err("Archive symlink leaves its release directory.".into());
                }
            } else if !target.starts_with(current)
                || !target
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
            {
                return Err("Archive hardlink leaves its release directory.".into());
            }
            links.push((dest, target, ty.is_symlink()));
        } else {
            return Err("Unsupported special file in archive.".into());
        }
    }
    // Hard links target regular files; symlinks are created last to prevent writes through them.
    for (dest, target, sym) in &links {
        if !sym {
            let source = stage.join(target);
            if !fs::symlink_metadata(&source)?.is_file() {
                return Err("Invalid hardlink target.".into());
            }
            fs::hard_link(source, dest)?;
        }
    }
    for (dest, target, sym) in links {
        if sym {
            symlink(target, dest)?;
        }
    }
    let unpacked = stage.join(top.ok_or("Archive is empty.")?);
    for expected in ["compatibilitytool.vdf", "proton"] {
        if !fs::symlink_metadata(unpacked.join(expected))?.is_file() {
            return Err("Missing release descriptor or launcher.".into());
        }
    }
    Ok(unpacked)
}

pub fn install(requested: &str, cancel: &AtomicBool) -> Result<String> {
    if requested != "latest" && !version(requested) {
        return Err("Invalid GE-Proton tag.".into());
    }
    let root = native_root()?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(1800)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(1500)))
        .https_only(true)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent("SteamOS-Toolbox")
        .build()
        .into();
    let suffix = if requested == "latest" {
        "latest".to_owned()
    } else {
        format!("tags/{requested}")
    };
    let mut metadata = agent.get(format!("{API}{suffix}")).call()?;
    let release: Release =
        serde_json::from_slice(&bounded(metadata.body_mut().as_reader(), 2 * 1024 * 1024)?)?;
    if requested != "latest" && requested != release.tag_name {
        return Err("Release tag does not match request.".into());
    }
    let (tar, sum) = select(&release)?;
    let dir = directory(&root, true)?;
    let final_path = dir.join(&release.tag_name);
    if fs::symlink_metadata(&final_path).is_ok() {
        return Err("This GE-Proton version already exists; nothing replaced.".into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".toolbox-ge-")
        .tempdir_in(&dir)?;
    let mut sum_response = agent.get(&sum.browser_download_url).call()?;
    let expected = checksum(
        &String::from_utf8(bounded(sum_response.body_mut().as_reader(), 4096)?)?,
        &tar.name,
    )?;
    let archive = stage.path().join("release.tar.gz");
    download(&agent, tar, &archive, &expected, cancel)?;
    let stem = tar.name.trim_end_matches(".tar.gz");
    let unpacked = extract(
        fs::File::open(archive)?,
        stage.path(),
        &release.tag_name,
        stem,
        cancel,
    )?;
    cancelled(cancel)?;
    fs::write(unpacked.join(MARKER), format!("{}\n", release.tag_name))?;
    // Atomically commit without overwriting an existing directory, even under a race.
    crate::safe_fs::rename_new(&unpacked, &final_path)?;
    Ok(release.tag_name)
}

pub fn remove(tag: &str) -> Result<()> {
    if !version(tag) {
        return Err("Invalid GE-Proton tag.".into());
    }
    let root = native_root()?;
    let dir = directory(&root, false)?;
    let path = dir.join(tag);
    if !managed(&path) {
        return Err("Only releases installed by SteamOS Toolbox can be removed here.".into());
    }
    crate::safe_fs::require_steam_closed()?;
    let quarantine = tempfile::Builder::new()
        .prefix(".toolbox-ge-remove-")
        .tempdir_in(&dir)?;
    fs::rename(path, quarantine.path().join(tag))?;
    quarantine.close()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};

    #[test]
    fn accepts_new_arch_specific_pair_not_aarch64() {
        let tag = "GE-Proton11-17";
        let asset = |suffix: &str| Asset {
            name: format!("{tag}-{suffix}"),
            size: 128,
            browser_download_url: format!("{REPO}{tag}/{tag}-{suffix}"),
        };
        let r = Release {
            tag_name: tag.into(),
            assets: vec![
                asset("aarch64.tar.gz"),
                asset("aarch64.sha512sum"),
                asset("x86_64.tar.gz"),
                asset("x86_64.sha512sum"),
            ],
        };
        assert!(select(&r).unwrap().0.name.ends_with("x86_64.tar.gz"));
        assert!(
            checksum(
                &format!("{} *{}", "a".repeat(128), r.assets[2].name),
                &r.assets[2].name
            )
            .is_ok()
        );
        assert!(
            checksum(
                &format!("{} {}", "a".repeat(128), r.assets[0].name),
                &r.assets[2].name
            )
            .is_err()
        );
    }

    fn example(target: &str) -> Vec<u8> {
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for path in ["GE-Proton9-2/proton", "GE-Proton9-2/compatibilitytool.vdf"] {
            let mut h = tar::Header::new_gnu();
            h.set_size(1);
            h.set_mode(0o755);
            tar.append_data(&mut h, path, &b"x"[..]).unwrap();
        }
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        h.set_mode(0o777);
        tar.append_link(&mut h, "GE-Proton9-2/sub/link", target)
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn extracts_valid_layout_and_rejects_escaping_links() {
        for (link, ok) in [
            ("../proton", true),
            ("../../outside", false),
            ("/etc/passwd", false),
        ] {
            let stage = tempfile::tempdir().unwrap();
            assert_eq!(
                extract(
                    &example(link)[..],
                    stage.path(),
                    "GE-Proton9-2",
                    "",
                    &AtomicBool::new(false)
                )
                .is_ok(),
                ok
            );
        }
    }
}
