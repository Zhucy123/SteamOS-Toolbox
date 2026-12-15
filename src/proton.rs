//! Verified native Steam compatibility-tool installs without shell or sudo.
use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256, Sha512};
use std::os::fd::AsRawFd;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    env, fs,
    io::{self, BufReader, Read, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const REPO: &str = "https://github.com/GloriousEggroll/proton-ge-custom/releases/download/";
const API: &str = "https://api.github.com/repos/GloriousEggroll/proton-ge-custom/releases/";
const CACHY_REPO: &str = "https://github.com/CachyOS/proton-cachyos/releases/download/";
const CACHY_API: &str = "https://api.github.com/repos/CachyOS/proton-cachyos/releases";
const DW_REPO: &str = "https://github.com/dawn-winery/dwproton-mirror/releases/download/";
const DW_API: &str = "https://api.github.com/repos/dawn-winery/dwproton-mirror/releases";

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
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

pub fn valid_ge_tag(s: &str) -> bool {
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
    if !valid_ge_tag(tag) {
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

pub fn valid_cachy_tag(tag: &str) -> bool {
    let Some(rest) = tag
        .strip_prefix("cachyos-")
        .and_then(|s| s.strip_suffix("-slr"))
    else {
        return false;
    };
    let Some((version, date)) = rest.split_once('-') else {
        return false;
    };
    let Some((major, minor)) = version.split_once('.') else {
        return false;
    };
    [major, minor]
        .iter()
        .all(|n| !n.is_empty() && n.len() <= 3 && n.bytes().all(|c| c.is_ascii_digit()))
        && date.len() == 8
        && date.bytes().all(|c| c.is_ascii_digit())
}

#[derive(Clone, Copy, Debug)]
pub enum XzFamily {
    Cachy,
    Dw,
}

impl XzFamily {
    const ALL: [Self; 2] = [Self::Cachy, Self::Dw];
    pub fn label(self) -> &'static str {
        match self {
            Self::Cachy => "CachyOS Proton SLR",
            Self::Dw => "DW Proton",
        }
    }

    pub fn valid_tag(self, tag: &str) -> bool {
        match self {
            Self::Cachy => valid_cachy_tag(tag),
            Self::Dw => tag
                .strip_prefix("dwproton-")
                .and_then(|n| n.split_once('-'))
                .and_then(|(version, build)| version.split_once('.').map(|(a, b)| [a, b, build]))
                .is_some_and(|xs| {
                    xs.iter().all(|n| {
                        !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit())
                    })
                }),
        }
    }

    fn source(self) -> (&'static str, &'static str) {
        match self {
            Self::Cachy => (CACHY_API, CACHY_REPO),
            Self::Dw => (DW_API, DW_REPO),
        }
    }

    fn filename(self, tag: &str) -> String {
        let prefix = if matches!(self, Self::Cachy) {
            "proton-"
        } else {
            ""
        };
        format!("{prefix}{tag}-x86_64.tar.xz")
    }
}

fn select_xz(release: &Release, family: XzFamily) -> Result<(&Asset, &str)> {
    if release.draft || release.prerelease || !family.valid_tag(&release.tag_name) {
        return Err("Expected a stable compatibility-tool release.".into());
    }
    let expected = family.filename(&release.tag_name);
    let (_, repo) = family.source();
    let destination = format!("{repo}{}/{expected}", release.tag_name);
    let mut entries = release.assets.iter().filter(|a| a.name == expected);
    let item = entries
        .next()
        .ok_or("The release does not publish a generic x86_64 archive.")?;
    if entries.next().is_some()
        || item.browser_download_url != destination
        || !(1..=MAX_DOWNLOAD).contains(&item.size)
    {
        return Err("Unexpected or ambiguous official release asset.".into());
    }
    let digest = item
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("No SHA-256 in official release metadata; refusing download.")?;
    Ok((item, digest))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SteamTarget {
    Native,
    Flatpak,
}

impl SteamTarget {
    pub const ALL: [Self; 2] = [Self::Native, Self::Flatpak];

    pub fn label(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Native, true) => "Native Steam",
            (Self::Native, false) => "原生 Steam",
            (Self::Flatpak, _) => "Flatpak Steam",
        }
    }

    /// Same read-only checks as the installer. Installation still rechecks its target.
    pub fn available(self) -> bool {
        self.root().is_ok()
    }

    fn root(self) -> Result<PathBuf> {
        let home = PathBuf::from(env::var_os("HOME").ok_or("HOME is missing.")?).canonicalize()?;
        let flatpak_installed = self == Self::Flatpak
            && matches!(crate::flatpak::installed(), crate::flatpak::Status::Available(apps)
                if apps.iter().any(|app| app.id == "com.valvesoftware.Steam"));
        root_from(&home, self, flatpak_installed)
    }
}

pub fn native_root() -> Result<PathBuf> {
    SteamTarget::Native.root()
}

fn root_from(home: &Path, target: SteamTarget, flatpak_installed: bool) -> Result<PathBuf> {
    let sandbox = home.join(".var/app");
    match target {
        SteamTarget::Native => {
            let resolved_sandbox = sandbox.canonicalize().ok();
            for candidate in [".local/share/Steam", ".steam/root", ".steam/steam"] {
                if let Ok(real) = home.join(candidate).canonicalize()
                    && real.starts_with(home)
                    && real != home
                    && !real.starts_with(&sandbox)
                    && !resolved_sandbox
                        .as_ref()
                        .is_some_and(|path| real.starts_with(path))
                    && owned_steam_root(&real)
                {
                    return Ok(real);
                }
            }
            Err("No verified native Steam data directory under HOME.".into())
        }
        SteamTarget::Flatpak => {
            if !flatpak_installed {
                return Err("Flatpak Steam (com.valvesoftware.Steam) is not installed or cannot be verified.".into());
            }
            let root = sandbox.join("com.valvesoftware.Steam/data/Steam");
            if root.canonicalize().ok().as_deref() != Some(root.as_path())
                || !owned_steam_root(&root)
            {
                return Err("Start Flatpak Steam once; a real user-owned sandbox data directory is required.".into());
            }
            let mut cursor = root.as_path();
            while cursor != home {
                let meta = fs::symlink_metadata(cursor)?;
                if !meta.is_dir()
                    || meta.uid() != unsafe { libc::geteuid() }
                    || meta.mode() & 0o022 != 0
                {
                    return Err(
                        "Flatpak Steam data path is not completely user-owned and protected."
                            .into(),
                    );
                }
                cursor = cursor.parent().ok_or("Flatpak Steam path left HOME.")?;
            }
            Ok(root)
        }
    }
}

fn owned_steam_root(real: &Path) -> bool {
    let owned = |path: &Path| {
        fs::symlink_metadata(path).is_ok_and(|m| {
            m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o022 == 0
        })
    };
    owned(real) && owned(&real.join("steamapps"))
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
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return Err("compatibilitytools.d is not a real directory.".into());
    }
    Ok(path)
}

fn external_xz_name(name: &str) -> bool {
    XzFamily::ALL.iter().any(|family| {
        let Some(base) = name.strip_suffix("-x86_64") else {
            return false;
        };
        let tag = if matches!(family, XzFamily::Cachy) {
            base.strip_prefix("proton-").unwrap_or("")
        } else {
            base
        };
        family.valid_tag(tag)
    })
}

fn known_directory_name(name: &str) -> bool {
    valid_ge_tag(name) || XzFamily::ALL.iter().any(|f| f.valid_tag(name)) || external_xz_name(name)
}

#[derive(Clone, Debug)]
pub struct ExternalRequest {
    name: String,
    restore: bool,
}

const EXTERNAL_HOLD: &str = ".steamos-toolbox-parked-proton";

impl ExternalRequest {
    pub fn parse(name: &str, restore: bool) -> std::result::Result<Self, &'static str> {
        if !known_directory_name(name) {
            return Err(
                "Use an exact installed GE-Proton, CachyOS SLR, or DW Proton directory name.",
            );
        }
        Ok(Self {
            name: name.to_owned(),
            restore,
        })
    }

    pub fn describe(&self, target: SteamTarget, en: bool) -> String {
        let name = &self.name;
        let client = target.label(en);
        match (self.restore, en) {
            (false, true) => format!(
                "Park external {name} outside {client}'s scan directory without deleting it. Quit Steam and running games. Other installs, game data and launch options stay unchanged."
            ),
            (false, false) => format!(
                "将外部安装的 {name} 移出 {client} 的扫描目录，保留原文件。请退出 Steam 和游戏。不改其他安装、游戏数据或启动参数。"
            ),
            (true, true) => format!(
                "Return parked external {name} to {client} without overwriting anything. Quit Steam and running games. This neither verifies nor runs the external tool."
            ),
            (true, false) => format!(
                "将已移出的 {name} 恢复到 {client}，不覆盖文件。请退出 Steam 和游戏；不会验证其发布方或运行兼容层。"
            ),
        }
    }

    pub fn run(&self, target: SteamTarget) -> Result<PathBuf> {
        if unsafe { libc::geteuid() } == 0 {
            return Err("Run as the regular Steam user.".into());
        }
        let root = target.root()?;
        crate::safe_fs::require_steam_closed()?;
        self.run_at(&root, crate::safe_fs::require_steam_closed)
    }

    fn run_at(&self, root: &Path, check_idle: impl Fn() -> io::Result<()>) -> Result<PathBuf> {
        let active = directory(root, false)?;
        let held = root.join(EXTERNAL_HOLD);
        let (from, to) = if self.restore {
            (&held, &active)
        } else {
            (&active, &held)
        };
        let source = from.join(&self.name);
        let dest = to.join(&self.name);
        let before = external_tree(&source)?;
        check_idle()?;
        let hold_file = hold_dir(root, !self.restore)?;
        if unsafe { libc::flock(hold_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err("Another external Proton operation is in progress.".into());
        }
        let parents = [active.as_path(), held.as_path()];
        let held_identity = hold_file.metadata()?;
        if held_identity.dev() != before.dev() {
            return Err(
                "The tool and its parking directory must be on the same filesystem.".into(),
            );
        }
        let active_identity = fs::symlink_metadata(&active)?;
        if active_identity.dev() != before.dev() {
            return Err(
                "The parking directory and Steam tool directory must be on the same filesystem."
                    .into(),
            );
        }
        crate::maintenance::reject_mounts(&source, &parents)?;
        crate::maintenance::reject_mounts(&dest, &parents)?;
        let verify_same = |left: &fs::Metadata, right: &fs::Metadata| {
            left.is_dir()
                && right.is_dir()
                && left.dev() == right.dev()
                && left.ino() == right.ino()
        };
        if !verify_same(&before, &external_tree(&source)?)
            || !verify_same(&held_identity, &hold_dir(root, false)?.metadata()?)
            || !verify_same(
                &active_identity,
                &fs::symlink_metadata(directory(root, false)?)?,
            )
        {
            return Err("The verified directories changed before the move.".into());
        }
        check_idle()?;
        crate::safe_fs::rename_new(&source, &dest)?;
        match external_tree(&dest) {
            Ok(meta) if verify_same(&before, &meta) => (),
            _ => {
                // The result is not what was approved. Return the moved object
                // without overwriting a concurrently created name.
                crate::safe_fs::rename_new(&dest, &source).map_err(|e| {
                    io::Error::other(format!(
                        "Tool directory changed; could not return it from {}: {e}",
                        dest.display()
                    ))
                })?;
                return Err("The external tool changed while being moved; it was returned.".into());
            }
        }
        hold_file.sync_all()?;
        fs::File::open(&active)?.sync_all()?;
        Ok(dest)
    }
}

fn hold_dir(root: &Path, create: bool) -> io::Result<fs::File> {
    use std::os::unix::fs::DirBuilderExt;
    let held = root.join(EXTERNAL_HOLD);
    if create {
        match fs::DirBuilder::new().mode(0o700).create(&held) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(held)?;
    let m = f.metadata()?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "Expected a private parked-tools directory owned by this user.",
        ));
    }
    Ok(f)
}

fn external_tree(path: &Path) -> io::Result<fs::Metadata> {
    let uid = unsafe { libc::geteuid() };
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "Expected a protected user-owned external Proton directory, not a link.",
        ));
    }
    match fs::symlink_metadata(path.join(MARKER)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::other(
                "Toolbox-managed or ambiguous versions are not external.",
            ));
        }
    };
    for name in ["proton", "compatibilitytool.vdf"] {
        let f = fs::symlink_metadata(path.join(name))?;
        if !f.is_file() || f.uid() != uid || f.mode() & 0o022 != 0 || f.len() == 0 {
            return Err(io::Error::other(
                "The external directory lacks a regular tool launcher and manifest.",
            ));
        }
    }
    Ok(m)
}

pub fn parked_external(target: SteamTarget) -> Result<Vec<String>> {
    parked_at(&target.root()?)
}

fn parked_at(root: &Path) -> Result<Vec<String>> {
    match hold_dir(root, false) {
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut names = Vec::new();
    for entry in fs::read_dir(root.join(EXTERNAL_HOLD))? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string()
            && known_directory_name(&name)
            && external_tree(&entry.path()).is_ok()
        {
            names.push(name);
        }
    }
    names.sort_unstable();
    Ok(names)
}

pub fn installed(target: SteamTarget) -> Result<Vec<(String, bool)>> {
    installed_at(&target.root()?)
}

fn installed_at(root: &Path) -> Result<Vec<(String, bool)>> {
    let dir = match directory(root, false) {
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
        if known_directory_name(&name) && entry.file_type()?.is_dir() {
            let owned = managed(&entry.path(), &name);
            versions.push((name, owned));
        }
    }
    versions.sort_unstable();
    Ok(versions)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalState {
    Managed,
    External,
    Parked,
    Unavailable,
}

/// Resolve each client once. A missing client and a failed inventory are distinct.
pub fn local_versions(client: SteamTarget) -> Option<Result<Vec<(String, LocalState)>>> {
    let root = client.root().ok()?;
    Some(versions_at(&root))
}

fn versions_at(root: &Path) -> Result<Vec<(String, LocalState)>> {
    let active = installed_at(root)?;
    let parked = parked_at(root)?;
    let mut versions = Vec::new();
    let vacant = |path: PathBuf| {
        fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    };
    for (name, owned) in active {
        let state = if owned {
            LocalState::Managed
        } else if vacant(root.join(EXTERNAL_HOLD).join(&name))
            && external_tree(&root.join("compatibilitytools.d").join(&name)).is_ok()
        {
            LocalState::External
        } else {
            LocalState::Unavailable
        };
        versions.push((name, state));
    }
    for name in parked {
        let state = if vacant(root.join("compatibilitytools.d").join(&name)) {
            LocalState::Parked
        } else {
            LocalState::Unavailable
        };
        versions.push((name, state));
    }
    Ok(versions)
}

fn managed(path: &Path, tag: &str) -> bool {
    let uid = unsafe { libc::geteuid() };
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.uid() == uid) {
        return false;
    }
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path.join(MARKER))
    else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.uid() == uid && m.nlink() == 1)
    {
        return false;
    }
    let Ok(data) = bounded(file, 160) else {
        return false;
    };
    data == format!("{tag}\n").as_bytes()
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

fn asset_response(agent: &ureq::Agent, url: &str) -> Result<ureq::http::Response<ureq::Body>> {
    let mut response = agent.get(url).call()?;
    if response.status().is_redirection() {
        let final_url = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .filter(|s| {
                s.starts_with("https://release-assets.githubusercontent.com/")
                    || s.starts_with("https://objects.githubusercontent.com/")
            })
            .ok_or("Unexpected GitHub asset redirect.")?;
        response = agent.get(final_url).call()?;
    }
    if response.status() != 200 {
        return Err("Expected a complete release response.".into());
    }
    Ok(response)
}

fn download<D: Digest>(
    agent: &ureq::Agent,
    asset: &Asset,
    target: &Path,
    expected: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut response = asset_response(agent, &asset.browser_download_url)?;
    let mut reader = response.body_mut().as_reader().take(asset.size + 1);
    let mut file = fs::File::create(target)?;
    let mut hash = D::new();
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
    if actual != asset.size
        || !hash
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .eq_ignore_ascii_case(expected)
    {
        return Err("Archive checksum or size does not match the official release.".into());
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

fn confined_chain(link: &Path, target: &Path, links: &HashMap<PathBuf, PathBuf>) -> bool {
    use std::ffi::OsString;
    fn segments(p: &Path) -> Option<VecDeque<OsString>> {
        p.components()
            .filter_map(|item| match item {
                Component::Normal(piece) => Some(Some(piece.to_owned())),
                Component::ParentDir => Some(Some("..".into())),
                Component::CurDir => None,
                _ => Some(None),
            })
            .collect()
    }
    let Some(mut pending) = segments(target) else {
        return false;
    };
    let Some(base) = link.parent() else {
        return false;
    };
    let mut resolved = base.to_owned();
    let mut redirects = 0;
    while let Some(part) = pending.pop_front() {
        if part == ".." {
            if resolved.components().count() <= 1 {
                return false;
            }
            resolved.pop();
        } else {
            resolved.push(part);
            if let Some(target) = links.get(&resolved) {
                redirects += 1;
                if redirects > 40 {
                    return false;
                }
                resolved.pop();
                let Some(mut replacement) = segments(target) else {
                    return false;
                };
                replacement.append(&mut pending);
                pending = replacement;
            }
        }
    }
    true
}

#[cfg(test)]
fn extract(
    input: impl Read,
    stage: &Path,
    tag: &str,
    stem: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    extract_tar(
        GzDecoder::new(BufReader::new(input)),
        stage,
        tag,
        stem,
        cancel,
    )
}

fn extract_tar(
    decoder: impl Read,
    stage: &Path,
    tag: &str,
    stem: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let mut archive = tar::Archive::new(decoder);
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
    let symlinks: HashMap<_, _> = links
        .iter()
        .filter(|(_, _, symbolic)| *symbolic)
        .map(|(dest, target, _)| {
            (
                dest.strip_prefix(stage)
                    .expect("our own staging path")
                    .to_owned(),
                target.clone(),
            )
        })
        .collect();
    for (link, target) in &symlinks {
        if !confined_chain(link, target, &symlinks) {
            return Err("Chained symlink leaves the release directory or loops.".into());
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

fn github_agent() -> ureq::Agent {
    github_agent_with_timeout(Duration::from_secs(1800))
}

fn github_agent_with_timeout(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(1500)))
        .https_only(true)
        .max_redirects(0)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent("SteamOS-Toolbox")
        .build()
        .into()
}

#[derive(Clone, Copy)]
pub enum ReleaseFamily {
    Ge,
    Xz(XzFamily),
}

impl ReleaseFamily {
    /// Unlike the "latest" action, an explicitly typed tag must match this family.
    pub fn valid_tag(self, tag: &str) -> bool {
        match self {
            Self::Ge => valid_ge_tag(tag),
            Self::Xz(family) => family.valid_tag(tag),
        }
    }

    /// Keep the graphical picker on the same allowlist as the offline installer.
    pub fn pinned_archive(self) -> Option<(&'static str, &'static str)> {
        OFFLINE_RELEASES
            .iter()
            .find(|release| self.valid_tag(release.tag))
            .map(|release| (release.tag, release.name))
    }
}

pub enum ReleaseList {
    Available(Vec<String>),
    Limited { retry_minutes: Option<u32> },
}

fn retry_minutes(retry_after: Option<&str>, reset: Option<&str>, now: u64) -> Option<u32> {
    let seconds = retry_after
        .and_then(|value| value.parse::<u64>().ok())
        .or_else(|| reset?.parse::<u64>().ok()?.checked_sub(now))?;
    (1..=86400)
        .contains(&seconds)
        .then(|| seconds.div_ceil(60) as u32)
}

/// Read metadata only. The installer fetches and verifies the selected tag again.
pub fn available_releases(target: SteamTarget, family: ReleaseFamily) -> Result<ReleaseList> {
    if !cfg!(target_arch = "x86_64") {
        return Err("Only x86_64 builds are supported.".into());
    }
    let installed = installed(target)?;
    let api = match family {
        ReleaseFamily::Ge => API.trim_end_matches('/'),
        ReleaseFamily::Xz(xz) => xz.source().0,
    };
    let mut response = github_agent_with_timeout(Duration::from_secs(20))
        .get(format!("{api}?per_page=30"))
        .config()
        .http_status_as_error(false)
        .build()
        .call()?;
    let header = |name: &str| response.headers().get(name)?.to_str().ok();
    if response.status().as_u16() == 429
        || (response.status().as_u16() == 403
            && (header("x-ratelimit-remaining") == Some("0") || header("retry-after").is_some()))
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        return Ok(ReleaseList::Limited {
            retry_minutes: retry_minutes(header("retry-after"), header("x-ratelimit-reset"), now),
        });
    }
    if response.status() != ureq::http::StatusCode::OK {
        return Err("Expected a complete list of releases.".into());
    }
    let data = bounded(response.body_mut().as_reader(), 4 * 1024 * 1024)?;
    Ok(ReleaseList::Available(available_tags(
        family,
        serde_json::from_slice(&data)?,
        &installed,
    )))
}

fn available_tags(
    family: ReleaseFamily,
    releases: Vec<Release>,
    installed: &[(String, bool)],
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for release in releases {
        if release.draft || release.prerelease {
            continue;
        }
        let stem = match family {
            ReleaseFamily::Ge if select(&release).is_ok() => {
                format!("{}-x86_64", release.tag_name)
            }
            ReleaseFamily::Xz(xz) if select_xz(&release, xz).is_ok() => xz
                .filename(&release.tag_name)
                .trim_end_matches(".tar.xz")
                .to_owned(),
            _ => continue,
        };
        let tag = release.tag_name;
        if seen.insert(tag.clone())
            && !installed
                .iter()
                .any(|(name, _)| *name == tag || *name == stem)
        {
            tags.push(tag);
        }
    }
    tags
}

#[derive(Clone, Copy, Debug)]
struct OfflineRelease {
    tag: &'static str,
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

// Exact stable x86-64 assets and asset digests from the upstream GitHub
// release metadata. The CLI accepts no user-provided checksum or release URL.
const OFFLINE_RELEASES: &[OfflineRelease] = &[
    OfflineRelease {
        tag: "GE-Proton11-17",
        name: "GE-Proton11-17-x86_64.tar.gz",
        size: 598_770_705,
        sha256: "2ea856b78585da26858095001c2f41daae4b418c024d26aa752e7b260fe94c78",
    },
    OfflineRelease {
        tag: "cachyos-11.0-20261015-slr",
        name: "proton-cachyos-11.0-20261015-slr-x86_64.tar.xz",
        size: 347_335_620,
        sha256: "35e16eab636724e3ed7aa8e2dbc33eb8e102e0c63bbc28b5a39af544c75d5bd3",
    },
    OfflineRelease {
        tag: "dwproton-11.0-18",
        name: "dwproton-11.0-18-x86_64.tar.xz",
        size: 342_163_436,
        sha256: "bfa4a6342238d0b88ab9588da3fd51ec69637008dfd82c2e2775a438e19e5290",
    },
];

#[derive(Clone, Debug)]
pub struct OfflineRequest {
    release: OfflineRelease,
    file: PathBuf,
}

impl OfflineRequest {
    pub fn parse(target: &str) -> std::result::Result<Self, &'static str> {
        let (tag, file) = target.split_once('|').ok_or(
            "Use a supported exact Proton release tag and absolute archive path separated by |.",
        )?;
        let file = PathBuf::from(file);
        if !file.is_absolute()
            || file.file_name().is_none()
            || file
                .as_os_str()
                .as_encoded_bytes()
                .iter()
                .any(|c| c.is_ascii_control() || *c == b'|')
            || file.components().any(|c| matches!(c, Component::ParentDir))
        {
            return Err("Use a regular local archive at a clean absolute path.");
        }
        let release = OFFLINE_RELEASES
            .iter()
            .find(|r| r.tag == tag)
            .copied()
            .ok_or("This exact release is not pinned for offline installation.")?;
        Ok(Self { release, file })
    }

    pub fn tag(&self) -> &'static str {
        self.release.tag
    }

    pub fn source_path(&self) -> &Path {
        &self.file
    }

    pub fn install(&self, steam: SteamTarget, cancel: &AtomicBool) -> Result<String> {
        if !cfg!(target_arch = "x86_64") || unsafe { libc::geteuid() } == 0 {
            return Err("Use x86_64 and run as the regular Steam user.".into());
        }
        install_offline_at(&steam.root()?, &self.file, self.release, cancel)?;
        Ok(self.release.tag.to_owned())
    }
}

fn verified_offline_copy(
    root: &Path,
    input: &Path,
    release: OfflineRelease,
    cancel: &AtomicBool,
) -> Result<fs::File> {
    cancelled(cancel)?;
    let mut source = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(input)?;
    let metadata = source.metadata()?;
    if !metadata.is_file()
        || metadata.len() != release.size
        || !(1..=MAX_DOWNLOAD).contains(&release.size)
    {
        return Err("Expected a regular local file of the exact published size.".into());
    }
    // Anonymous/open temporary file: extraction uses only the bytes we hashed,
    // never reopens the source or hashes one pathname and extracts another.
    let mut copy = tempfile::tempfile_in(root)?;
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut chunk = [0_u8; 128 * 1024];
    loop {
        cancelled(cancel)?;
        let read = source.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > release.size {
            return Err("The archive changed during verification.".into());
        }
        let bytes = &chunk[..read];
        hash.update(bytes);
        copy.write_all(bytes)?;
    }
    if total != release.size || format!("{:x}", hash.finalize()) != release.sha256 {
        return Err("The archive does not match the pinned official SHA-256.".into());
    }
    copy.rewind()?;
    Ok(copy)
}

fn install_offline_at(
    root: &Path,
    input: &Path,
    release: OfflineRelease,
    cancel: &AtomicBool,
) -> Result<()> {
    let (stem, xz) = if let Some(stem) = release.name.strip_suffix(".tar.xz") {
        (stem, true)
    } else {
        (
            release
                .name
                .strip_suffix(".tar.gz")
                .ok_or("Unknown offline archive format.")?,
            false,
        )
    };
    let archive = verified_offline_copy(root, input, release, cancel)?;
    let dir = directory(root, true)?;
    let final_path = dir.join(release.tag);
    if fs::symlink_metadata(&final_path).is_ok() || fs::symlink_metadata(dir.join(stem)).is_ok() {
        return Err("This Proton version already exists; nothing replaced.".into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".toolbox-proton-offline-")
        .tempdir_in(&dir)?;
    let unpacked = if xz {
        let stream = xz2::stream::Stream::new_stream_decoder(256 * 1024 * 1024, 0)?;
        extract_tar(
            xz2::read::XzDecoder::new_stream(archive, stream),
            stage.path(),
            release.tag,
            stem,
            cancel,
        )?
    } else {
        extract_tar(
            GzDecoder::new(BufReader::new(archive)),
            stage.path(),
            release.tag,
            stem,
            cancel,
        )?
    };
    cancelled(cancel)?;
    fs::write(unpacked.join(MARKER), format!("{}\n", release.tag))?;
    crate::safe_fs::rename_new(&unpacked, &final_path)?;
    Ok(())
}

pub fn install(target: SteamTarget, requested: &str, cancel: &AtomicBool) -> Result<String> {
    if requested != "latest" && !valid_ge_tag(requested) {
        return Err("Invalid GE-Proton tag.".into());
    }
    if unsafe { libc::geteuid() } == 0 {
        return Err("Run as the regular Steam user.".into());
    }
    let root = target.root()?;
    let agent = github_agent();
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
    let mut sum_response = asset_response(&agent, &sum.browser_download_url)?;
    let expected = checksum(
        &String::from_utf8(bounded(sum_response.body_mut().as_reader(), 4096)?)?,
        &tar.name,
    )?;
    let archive = stage.path().join("release.tar.gz");
    download::<Sha512>(&agent, tar, &archive, &expected, cancel)?;
    let stem = tar.name.trim_end_matches(".tar.gz");
    let unpacked = extract_tar(
        GzDecoder::new(BufReader::new(fs::File::open(archive)?)),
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

pub fn install_xz(
    target: SteamTarget,
    family: XzFamily,
    requested: &str,
    cancel: &AtomicBool,
) -> Result<String> {
    if !cfg!(target_arch = "x86_64") || (requested != "latest" && !family.valid_tag(requested)) {
        return Err("Use a stable tag of the selected family on x86_64 SteamOS.".into());
    }
    if unsafe { libc::geteuid() } == 0 {
        return Err("Run as the regular Steam user.".into());
    }
    let root = target.root()?;
    let agent = github_agent();
    let (api, _) = family.source();
    let release = if requested == "latest" {
        let mut metadata = agent.get(format!("{api}?per_page=30")).call()?;
        let releases: Vec<Release> =
            serde_json::from_slice(&bounded(metadata.body_mut().as_reader(), 4 * 1024 * 1024)?)?;
        releases
            .into_iter()
            .find(|r| !r.draft && !r.prerelease && family.valid_tag(&r.tag_name))
            .ok_or("No stable release found for the selected family.")?
    } else {
        let mut metadata = agent.get(format!("{api}/tags/{requested}")).call()?;
        serde_json::from_slice(&bounded(metadata.body_mut().as_reader(), 2 * 1024 * 1024)?)?
    };
    if requested != "latest" && requested != release.tag_name {
        return Err("Official release tag did not match the request.".into());
    }
    let (asset, digest) = select_xz(&release, family)?;
    let dir = directory(&root, true)?;
    let final_path = dir.join(&release.tag_name);
    if fs::symlink_metadata(&final_path).is_ok()
        || fs::symlink_metadata(dir.join(asset.name.trim_end_matches(".tar.xz"))).is_ok()
    {
        return Err("This Proton version already exists; nothing replaced.".into());
    }
    let stage = tempfile::Builder::new()
        .prefix(".toolbox-proton-")
        .tempdir_in(&dir)?;
    let archive = stage.path().join("release.tar.xz");
    download::<Sha256>(&agent, asset, &archive, digest, cancel)?;
    install_xz_archive(
        &archive,
        stage.path(),
        &release.tag_name,
        &asset.name,
        &final_path,
        cancel,
    )?;
    Ok(release.tag_name)
}

fn install_xz_archive(
    archive: &Path,
    stage: &Path,
    tag: &str,
    name: &str,
    dest: &Path,
    cancel: &AtomicBool,
) -> Result<()> {
    let stream = xz2::stream::Stream::new_stream_decoder(256 * 1024 * 1024, 0)?;
    let decoder = xz2::read::XzDecoder::new_stream(fs::File::open(archive)?, stream);
    let unpacked = extract_tar(
        decoder,
        stage,
        tag,
        name.trim_end_matches(".tar.xz"),
        cancel,
    )?;
    cancelled(cancel)?;
    fs::write(unpacked.join(MARKER), format!("{tag}\n"))?;
    crate::safe_fs::rename_new(&unpacked, dest)?;
    Ok(())
}

pub fn remove(target: SteamTarget, tag: &str) -> Result<()> {
    if !valid_ge_tag(tag) && !XzFamily::ALL.iter().any(|family| family.valid_tag(tag)) {
        return Err("Invalid managed Proton tag.".into());
    }
    if unsafe { libc::geteuid() } == 0 {
        return Err("Run as the regular Steam user.".into());
    }
    let root = target.root()?;
    let dir = directory(&root, false)?;
    let path = dir.join(tag);
    if !managed(&path, tag) {
        return Err("Only releases installed by SteamOS Toolbox can be removed here.".into());
    }
    crate::safe_fs::require_steam_closed()?;
    crate::maintenance::reject_mounts(&path, &[])?;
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
    fn inventory_checks_managed_external_and_parked_destinations() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(versions_at(root).unwrap().is_empty());
        let name = "GE-Proton11-17";
        let active = directory(root, true).unwrap().join(name);
        fs::create_dir(&active).unwrap();
        let state = || versions_at(root).unwrap()[0].1;
        assert_eq!(state(), LocalState::Unavailable);
        fs::write(active.join(MARKER), format!("{name}\n")).unwrap();
        assert_eq!(state(), LocalState::Managed);
        fs::remove_file(active.join(MARKER)).unwrap();
        for file in ["proton", "compatibilitytool.vdf"] {
            fs::write(active.join(file), file).unwrap();
        }
        assert_eq!(state(), LocalState::External);
        hold_dir(root, true).unwrap();
        let held = root.join(EXTERNAL_HOLD).join(name);
        symlink("missing", &held).unwrap();
        assert_eq!(state(), LocalState::Unavailable);
        fs::remove_file(&held).unwrap();
        fs::rename(&active, &held).unwrap();
        assert_eq!(state(), LocalState::Parked);
        symlink("missing", &active).unwrap();
        assert_eq!(state(), LocalState::Unavailable);
    }

    #[test]
    fn external_proton_move_preserves_tree_and_refuses_conflicts_and_steam() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let dir = directory(&root, true).unwrap();
        let name = "dwproton-11.0-18-x86_64";
        let active = dir.join(name);
        fs::create_dir(&active).unwrap();
        for file in ["proton", "compatibilitytool.vdf"] {
            fs::write(active.join(file), file).unwrap();
        }
        symlink("proton", active.join("symlink-in-payload")).unwrap();
        fs::write(active.join(MARKER), "unexpected managed marker").unwrap();
        let park = ExternalRequest::parse(name, false).unwrap();
        let show = ExternalRequest::parse(name, true).unwrap();
        assert!(ExternalRequest::parse("../dwproton-11.0-18", false).is_err());
        assert!(park.run_at(&root, || Ok(())).is_err());
        fs::remove_file(active.join(MARKER)).unwrap();
        assert!(
            park.run_at(&root, || Err(io::Error::other("Steam active")))
                .is_err()
        );
        assert!(active.exists() && !root.join(EXTERNAL_HOLD).exists());
        let held = park.run_at(&root, || Ok(())).unwrap();
        assert!(!active.exists());
        assert_eq!(fs::read(held.join("proton")).unwrap(), b"proton");
        assert_eq!(
            fs::read_link(held.join("symlink-in-payload")).unwrap(),
            Path::new("proton")
        );
        symlink(&held, &active).unwrap();
        assert!(show.run_at(&root, || Ok(())).is_err());
        assert!(held.is_dir());
        fs::remove_file(&active).unwrap();
        assert_eq!(show.run_at(&root, || Ok(())).unwrap(), active);
        assert_eq!(
            fs::read(active.join("compatibilitytool.vdf")).unwrap(),
            b"compatibilitytool.vdf"
        );
        assert!(!held.exists());
    }

    #[test]
    fn steam_scope_roots_never_follow_aliases_into_the_other_installation() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().canonicalize().unwrap();
        let native = home.join(".local/share/Steam");
        let flat = home.join(".var/app/com.valvesoftware.Steam/data/Steam");
        for path in [&native, &flat] {
            fs::create_dir_all(path.join("steamapps")).unwrap();
        }
        assert_eq!(
            root_from(&home, SteamTarget::Native, false).unwrap(),
            native
        );
        assert_eq!(root_from(&home, SteamTarget::Flatpak, true).unwrap(), flat);
        assert!(root_from(&home, SteamTarget::Flatpak, false).is_err());
        fs::remove_dir_all(&native).unwrap();
        symlink(&flat, &native).unwrap();
        assert!(root_from(&home, SteamTarget::Native, true).is_err());
        fs::remove_file(&native).unwrap();
        fs::create_dir_all(native.join("steamapps")).unwrap();
        fs::remove_dir_all(&flat).unwrap();
        symlink(&native, &flat).unwrap();
        assert!(root_from(&home, SteamTarget::Flatpak, true).is_err());
        assert_eq!(root_from(&home, SteamTarget::Native, true).unwrap(), native);
    }

    #[test]
    fn fixture_can_stage_same_release_in_both_roots_without_overwrite() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().canonicalize().unwrap();
        let native = home.join(".local/share/Steam");
        let flat = home.join(".var/app/com.valvesoftware.Steam/data/Steam");
        for path in [&native, &flat] {
            fs::create_dir_all(path.join("steamapps")).unwrap();
        }
        let tag = "cachyos-11.0-20261015-slr";
        let name = XzFamily::Cachy.filename(tag);
        let stem = name.trim_end_matches(".tar.xz");
        let archive = home.join("test.tar.xz");
        let encoder = xz2::write::XzEncoder::new(fs::File::create(&archive).unwrap(), 1);
        let mut tar = tar::Builder::new(encoder);
        for item in ["proton", "compatibilitytool.vdf"] {
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o755);
            tar.append_data(&mut header, format!("{stem}/{item}"), &b"x"[..])
                .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
        let cancel = AtomicBool::new(false);
        for scope in SteamTarget::ALL {
            let root = root_from(&home, scope, true).unwrap();
            let dir = directory(&root, true).unwrap();
            let dest = dir.join(tag);
            let stage = tempfile::tempdir_in(&dir).unwrap();
            install_xz_archive(&archive, stage.path(), tag, &name, &dest, &cancel).unwrap();
            let unwanted = tempfile::tempdir_in(&dir).unwrap();
            assert!(
                install_xz_archive(&archive, unwanted.path(), tag, &name, &dest, &cancel).is_err()
            );
            assert!(managed(&dest, tag));
        }
        assert!(
            native
                .join("compatibilitytools.d")
                .join(tag)
                .join("proton")
                .exists()
        );
        assert!(
            flat.join("compatibilitytools.d")
                .join(tag)
                .join("proton")
                .exists()
        );
    }

    #[test]
    fn rate_limit_hints_are_bounded_and_round_up() {
        assert_eq!(retry_minutes(Some("61"), Some("200"), 150), Some(2));
        assert_eq!(retry_minutes(None, Some("200"), 150), Some(1));
        assert_eq!(retry_minutes(None, Some("200"), 201), None);
        assert_eq!(retry_minutes(Some("999999999"), None, 0), None);
        assert_eq!(retry_minutes(Some("bad"), None, 0), None);
    }

    #[test]
    fn release_picker_preserves_order_and_ignores_installed_duplicates_and_unverified_tags() {
        let ge = |number: u32| {
            let tag = format!("GE-Proton11-{number}");
            let assets = ["tar.gz", "sha512sum"]
                .map(|suffix| Asset {
                    name: format!("{tag}-x86_64.{suffix}"),
                    size: 200,
                    browser_download_url: format!("{REPO}{tag}/{tag}-x86_64.{suffix}"),
                    digest: None,
                })
                .into();
            Release {
                tag_name: tag,
                draft: false,
                prerelease: false,
                assets,
            }
        };
        let mut draft = ge(10);
        draft.draft = true;
        let mut pre = ge(9);
        pre.prerelease = true;
        let mut missing = ge(8);
        missing.assets.pop();
        let mut wrong_url = ge(7);
        wrong_url.assets[0].browser_download_url = "https://example.invalid/asset".into();
        let installed = [
            ("GE-Proton11-5".to_owned(), true),
            ("GE-Proton11-4-x86_64".to_owned(), false),
        ];
        let releases = vec![
            draft,
            pre,
            missing,
            wrong_url,
            ge(6),
            ge(5),
            ge(6),
            ge(4),
            ge(3),
        ];
        assert_eq!(
            available_tags(ReleaseFamily::Ge, releases, &installed),
            ["GE-Proton11-6", "GE-Proton11-3"]
        );
        assert!(available_tags(ReleaseFamily::Xz(XzFamily::Dw), vec![ge(6)], &[]).is_empty());
    }

    #[test]
    fn xz_metadata_pins_publisher_and_generic_architecture_and_requires_hash() {
        for (family, tag) in [
            (XzFamily::Cachy, "cachyos-11.0-20261015-slr"),
            (XzFamily::Dw, "dwproton-11.0-18"),
        ] {
            let asset = family.filename(tag);
            let release = || Release {
                tag_name: tag.into(),
                draft: false,
                prerelease: false,
                assets: vec![Asset {
                    name: asset.clone(),
                    size: 400,
                    digest: Some(format!("sha256:{}", "1".repeat(64))),
                    browser_download_url: format!("{}{tag}/{asset}", family.source().1),
                }],
            };
            let installed = [(asset.trim_end_matches(".tar.xz").to_owned(), false)];
            let tags = |installed: &[(String, bool)]| {
                available_tags(ReleaseFamily::Xz(family), vec![release()], installed)
            };
            assert_eq!(tags(&[]), [tag]);
            assert!(tags(&installed).is_empty());
            let mut release = release();
            assert!(select_xz(&release, family).is_ok());
            release.assets[0].digest = None;
            assert!(select_xz(&release, family).is_err());
            release.assets[0].digest = Some(format!("sha256:{}", "1".repeat(64)));
            release.assets[0].browser_download_url = "https://unrelated.example/file".into();
            assert!(select_xz(&release, family).is_err());
            release.prerelease = true;
            assert!(select_xz(&release, family).is_err());
        }
    }

    #[test]
    fn offline_proton_validates_both_formats_and_does_not_replace() {
        let cancel = AtomicBool::new(false);
        let test = tempfile::tempdir().unwrap();
        for xz in [false, true] {
            let name = if xz {
                "GE-Proton11-17-x86_64.tar.xz"
            } else {
                "GE-Proton11-17-x86_64.tar.gz"
            };
            let tag = "GE-Proton11-17";
            let base = test.path().join(if xz { "xz" } else { "gz" });
            fs::create_dir(&base).unwrap();
            let mut arch = tar::Builder::new(Vec::new());
            for file in ["compatibilitytool.vdf", "proton"] {
                let mut header = tar::Header::new_gnu();
                let contents = b"fixture; never executed";
                header.set_mode(0o755);
                header.set_size(contents.len() as u64);
                header.set_cksum();
                arch.append_data(&mut header, format!("{tag}/{file}"), contents.as_slice())
                    .unwrap();
            }
            let tar = arch.into_inner().unwrap();
            let bytes = if xz {
                let mut out = xz2::write::XzEncoder::new(Vec::new(), 1);
                out.write_all(&tar).unwrap();
                out.finish().unwrap()
            } else {
                let mut out = GzEncoder::new(Vec::new(), Compression::fast());
                out.write_all(&tar).unwrap();
                out.finish().unwrap()
            };
            let file = base.join("offline.pkg");
            let hash = format!("{:x}", Sha256::digest(&bytes));
            let spec = OfflineRelease {
                tag,
                name,
                size: bytes.len() as u64,
                sha256: Box::leak(hash.into_boxed_str()),
            };
            let mut wrong = bytes.clone();
            wrong[0] ^= 1;
            fs::write(&file, wrong).unwrap();
            assert!(install_offline_at(&base, &file, spec, &cancel).is_err());
            assert!(!base.join("compatibilitytools.d").exists());
            fs::write(&file, &bytes).unwrap();
            let link = base.join("linked.pkg");
            symlink(&file, &link).unwrap();
            assert!(install_offline_at(&base, &link, spec, &cancel).is_err());
            cancel.store(true, Ordering::Relaxed);
            assert!(install_offline_at(&base, &file, spec, &cancel).is_err());
            cancel.store(false, Ordering::Relaxed);
            install_offline_at(&base, &file, spec, &cancel).unwrap();
            let installed = base.join("compatibilitytools.d").join(tag);
            assert!(managed(&installed, tag));
            fs::write(installed.join("proton"), b"local change").unwrap();
            assert!(install_offline_at(&base, &file, spec, &cancel).is_err());
            assert_eq!(fs::read(installed.join("proton")).unwrap(), b"local change");
            assert_eq!(fs::read(file).unwrap(), bytes);
        }
    }

    #[test]
    fn chained_links_cannot_change_the_base_depth_to_escape() {
        let links = HashMap::from([(PathBuf::from("root/a/shallow"), PathBuf::from(".."))]);
        assert!(confined_chain(
            Path::new("root/link"),
            Path::new("a/shallow/proton"),
            &links
        ));
        assert!(!confined_chain(
            Path::new("root/link"),
            Path::new("a/shallow/../outside"),
            &links
        ));
    }

    #[test]
    #[ignore = "requires both official downloaded archives and unpack space; never starts Proton"]
    fn stages_verified_real_cachy_and_dw_releases() {
        for (family, key, tag, digest) in [
            (
                XzFamily::Cachy,
                "TOOLBOX_CACHY_TEST",
                "cachyos-11.0-20261015-slr",
                "35e16eab636724e3ed7aa8e2dbc33eb8e102e0c63bbc28b5a39af544c75d5bd3",
            ),
            (
                XzFamily::Dw,
                "TOOLBOX_DW_TEST",
                "dwproton-11.0-18",
                "bfa4a6342238d0b88ab9588da3fd51ec69637008dfd82c2e2775a438e19e5290",
            ),
        ] {
            let archive = PathBuf::from(env::var_os(key).expect(key));
            let mut input = fs::File::open(&archive).unwrap();
            let mut sha = Sha256::new();
            io::copy(&mut input, &mut sha).unwrap();
            assert_eq!(format!("{:x}", sha.finalize()), digest);
            let base = tempfile::tempdir().unwrap();
            let stage = base.path().join("stage");
            fs::create_dir(&stage).unwrap();
            let dest = base.path().join(tag);
            install_xz_archive(
                &archive,
                &stage,
                tag,
                &family.filename(tag),
                &dest,
                &AtomicBool::new(false),
            )
            .unwrap();
            assert!(managed(&dest, tag));
            assert!(dest.join("compatibilitytool.vdf").is_file());
            assert!(dest.join("proton").is_file());
        }
    }

    #[test]
    fn accepts_new_arch_specific_pair_not_aarch64() {
        let tag = "GE-Proton11-17";
        let asset = |suffix: &str| Asset {
            name: format!("{tag}-{suffix}"),
            size: 128,
            browser_download_url: format!("{REPO}{tag}/{tag}-{suffix}"),
            digest: None,
        };
        let r = Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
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
