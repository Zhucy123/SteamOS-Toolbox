//! User-scoped Decky service with official release verification and no system unit writes.
mod exchange;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const UNIT: &str = "steamos-toolbox-decky.service";
const API: &str = "https://api.github.com/repos/SteamDeckHomebrew/decky-loader/releases/latest";
const RELEASES: &str = "https://github.com/SteamDeckHomebrew/decky-loader/releases/download/";
const MAX_BINARY: u64 = 96 * 1024 * 1024;
const FILE: &str = "PluginLoader";
const RECEIPT: &str = "managed.json";
const UNIT_TEXT: &str = r#"# Managed by SteamOS Toolbox; never runs as root
[Unit]
Description=Decky Loader (SteamOS Toolbox user service)

[Service]
Type=simple
ExecStart="%h/.local/share/steamos-toolbox/decky-loader/PluginLoader"
WorkingDirectory="%h/.local/share/steamos-toolbox/decky-loader"
Environment="PRIVILEGED_PATH=%h/homebrew"
Environment="UNPRIVILEGED_PATH=%h/homebrew"
Environment=CHOWN_PLUGIN_PATH=0
Environment=KEEP_SYSTEMD_SERVICE=1
Environment=USE_CEF_CLOSE_WORKAROUND=0
Environment=SERVER_HOST=127.0.0.1
NoNewPrivileges=yes
Restart=on-failure
RestartSec=3
TimeoutStopSec=15

[Install]
WantedBy=default.target
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Install,
    InstallStopped,
    Update,
    RollbackUpdate,
    Activate,
    Remove,
    Start,
    Stop,
}

impl Operation {
    pub fn parse(op: &str) -> Result<Self, &'static str> {
        match op {
            "decky-service-install" => Ok(Self::Install),
            "decky-service-install-stopped" => Ok(Self::InstallStopped),
            "decky-service-update" => Ok(Self::Update),
            "decky-service-rollback-update" => Ok(Self::RollbackUpdate),
            "decky-service-activate" => Ok(Self::Activate),
            "decky-service-remove" => Ok(Self::Remove),
            "decky-service-start" => Ok(Self::Start),
            "decky-service-stop" => Ok(Self::Stop),
            _ => Err("Unknown Decky service action."),
        }
    }

    pub fn describe(self, en: bool) -> String {
        let (zh, english) = match self {
            Self::Install => (
                "从官方稳定发布下载并校验 Decky，安装到当前用户的 systemd 服务。会为自己的原生 Steam 启用 CEF 本地调试，需要重启 Steam。不会安装 root 版或覆盖已有服务。",
                "Install the verified official stable Decky loader as a user service. Enable CEF local debugging for your native Steam; restart Steam afterward. Do not install a root service or replace existing ones.",
            ),
            Self::InstallStopped => (
                "校验并安装 Decky 用户服务，不启动、不启用开机启动，留出恢复备份的机会。会为当前用户的原生 Steam 创建 CEF 本地调试标记。",
                "Install the verified Decky user service without starting it or enabling it at login. This allows restoring a backup first. Creates the native Steam CEF local debugging marker.",
            ),
            Self::Update => (
                "仅在工具箱 Decky 用户服务完全停止且无旧服务时，校验官方新版并原子换入，只保留原启用状态；不启动，不改插件和设置。",
                "While the exact Toolbox Decky user service is stopped and no legacy unit exists, verify and exchange the official newer loader. Never start it or change enablement, plugins, or settings.",
            ),
            Self::RollbackUpdate => (
                "仅在工具箱 Decky 用户服务完全停止时恢复上个已核验版本，不启动、不改插件和设置。",
                "Restore the previous verified loader only while the managed service is stopped; leave enablement, plugins, and settings unchanged.",
            ),
            Self::Activate => (
                "确认没有旧 Decky 服务后，启用并启动尚未启用的工具箱 Decky 用户服务。",
                "After verifying no legacy Decky service exists, enable and start the disabled Toolbox-managed Decky user service.",
            ),
            Self::Remove => (
                "移除本工具箱管理的 Decky 用户服务和加载器；保留插件和设置，只撤销此工具箱创建且未改动的调试标记。",
                "Uninstall the Toolbox-managed user service and executable. Keep plugins and settings; remove only the unchanged debugging marker created by the Toolbox.",
            ),
            Self::Start => (
                "启动工具箱管理的 Decky 用户服务。",
                "Start the Toolbox-managed Decky user service.",
            ),
            Self::Stop => (
                "停止工具箱管理的 Decky 用户服务，不卸载插件。",
                "Stop the Toolbox-managed Decky user service without removing plugins.",
            ),
        };
        if en { english.into() } else { zh.into() }
    }

    pub fn execute(self) -> io::Result<PathBuf> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other("Run the Toolbox as a regular user."));
        }
        let profile = crate::system::inspect();
        if profile.host_os != crate::system::HostOs::SteamOs || env::consts::ARCH != "x86_64" {
            return Err(io::Error::other(
                "This Decky user service targets x86_64 SteamOS.",
            ));
        }
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("Absolute HOME required."))?
            .canonicalize()?;
        owned(&home, uid, 0o022)?;
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let paths = Paths::new(&home, &config, uid)?;
        let service_lock =
            exchange::lock(&paths, matches!(self, Self::Install | Self::InstallStopped))?;
        match self {
            Self::Update | Self::RollbackUpdate => {
                let guard = || check_migration_unit(&paths, false);
                guard()?;
                if self == Self::RollbackUpdate {
                    return exchange::rollback(&paths, &service_lock, guard);
                }
                let (tag, digest, source) = download()?;
                exchange::update(
                    &paths,
                    &service_lock,
                    &tag,
                    &digest,
                    source.as_file(),
                    guard,
                )
            }
            Self::Install | Self::InstallStopped => {
                let native = crate::proton::native_root().map_err(io::Error::other)?;
                if !native.starts_with(&home) {
                    return Err(io::Error::other(
                        "Native Steam is outside the current home.",
                    ));
                }
                let check_clean = || -> io::Result<()> {
                    if trusted_state(false, "plugin_loader.service")?.loaded
                        || trusted_state(true, "plugin_loader.service")?.loaded
                        || trusted_state(true, UNIT)?.loaded
                    {
                        return Err(io::Error::other(
                            "Another Decky service exists. This installer will not replace it.",
                        ));
                    }
                    paths.clean_install()
                };
                check_clean()?;
                let (tag, digest, temp) = download()?;
                check_clean()?;
                let mode = if self == Self::InstallStopped {
                    InstallMode::Stopped
                } else {
                    InstallMode::StartNow
                };
                install(
                    &paths,
                    &native.join(".cef-enable-remote-debugging"),
                    &tag,
                    &digest,
                    temp.as_file(),
                    mode,
                    |action| match action {
                        "verify-staged" => check_migration_unit(&paths, true),
                        _ => control(action),
                    },
                )
            }
            Self::Activate => {
                check_migration_unit(&paths, true)?;
                if let Err(error) = control("enable-start") {
                    return match control("disable-stop") {
                        Ok(()) => Err(io::Error::other(format!(
                            "{error} The managed service was disabled and stopped; data was retained."
                        ))),
                        Err(rollback) => Err(io::Error::other(format!(
                            "{error} Could not confirm a stopped service: {rollback}. Data was retained."
                        ))),
                    };
                }
                Ok(paths.unit)
            }
            Self::Remove => uninstall(&paths, |action| {
                control(action)?;
                if action == "disable-stop" {
                    exchange::retain_for_removal(&paths, &service_lock)?;
                }
                Ok(())
            }),
            Self::Start | Self::Stop => {
                paths.receipt()?;
                if self == Self::Start
                    && (trusted_state(false, "plugin_loader.service")?.loaded
                        || trusted_state(true, "plugin_loader.service")?.loaded)
                {
                    return Err(io::Error::other("Another Decky service exists."));
                }
                control(if self == Self::Start { "start" } else { "stop" })?;
                Ok(paths.unit)
            }
        }
    }
}

/// Serialize legacy moves and state restores with service install/update/removal.
pub(crate) fn migration_lock(home: &Path, uid: u32) -> io::Result<exchange::ServiceLock> {
    owned(home, uid, 0o022)?;
    let paths = Paths::new(home, &home.join(".config"), uid)?;
    exchange::lock(&paths, true)
}

struct Paths {
    home: PathBuf,
    unit: PathBuf,
    data: PathBuf,
    uid: u32,
}

fn owned(path: &Path, uid: u32, mask: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & mask != 0 {
        return Err(io::Error::other(
            "Expected a real, user-owned directory with safe permissions.",
        ));
    }
    Ok(())
}

fn subtree(home: &Path, path: &Path, uid: u32, create: bool) -> io::Result<()> {
    let rel = path.strip_prefix(home).map_err(io::Error::other)?;
    let mut cur = home.to_path_buf();
    for component in rel.components() {
        let std::path::Component::Normal(entry) = component else {
            return Err(io::Error::other("Unsafe user path."));
        };
        cur.push(entry);
        if create {
            match fs::DirBuilder::new().mode(0o700).create(&cur) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        owned(&cur, uid, 0o022)?;
    }
    Ok(())
}

impl Paths {
    fn new(home: &Path, config: &Path, uid: u32) -> io::Result<Self> {
        let unit = config.join("systemd/user").join(UNIT);
        if !unit.starts_with(home) {
            return Err(io::Error::other(
                "User systemd directory is outside the current home.",
            ));
        }
        Ok(Self {
            home: home.into(),
            unit,
            data: home.join(".local/share/steamos-toolbox/decky-loader"),
            uid,
        })
    }
    fn clean_install(&self) -> io::Result<()> {
        for p in [&self.unit, &self.data] {
            match fs::symlink_metadata(p) {
                Ok(_) => {
                    return Err(io::Error::other(
                        "A service or prior install exists. Refusing to overwrite it.",
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    fn receipt(&self) -> io::Result<Receipt> {
        subtree(&self.home, &self.data, self.uid, false)?;
        subtree(
            &self.home,
            self.unit
                .parent()
                .ok_or_else(|| io::Error::other("Invalid unit path."))?,
            self.uid,
            false,
        )?;
        if read_file(&self.unit, 65536)? != UNIT_TEXT.as_bytes() {
            return Err(io::Error::other(
                "The service unit is not an unchanged Toolbox unit.",
            ));
        }
        let meta = read_file(&self.data.join(RECEIPT), 8192)?;
        let r: Receipt = serde_json::from_slice(&meta).map_err(io::Error::other)?;
        let binary = read_file(&self.data.join(FILE), MAX_BINARY)?;
        if sha(&binary) != r.digest {
            return Err(io::Error::other("The installed executable has changed."));
        }
        Ok(r)
    }
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Receipt {
    tag: String,
    digest: String,
    marker: Option<Marker>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Marker {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

fn track_marker(path: &Path) -> io::Result<Option<Marker>> {
    match fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => {
            let m = f.metadata()?;
            Ok(Some(Marker {
                path: path.into(),
                dev: m.dev(),
                ino: m.ino(),
            }))
        }
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn undo_marker(paths: &Paths, marker: &Marker) -> io::Result<()> {
    if !marker.path.starts_with(&paths.home)
        || marker.path.file_name().and_then(|n| n.to_str()) != Some(".cef-enable-remote-debugging")
    {
        return Ok(());
    }
    if let Some(p) = marker.path.parent() {
        subtree(&paths.home, p, paths.uid, false)?;
    }
    if fs::symlink_metadata(&marker.path).is_ok_and(|m| {
        m.is_file()
            && m.uid() == paths.uid
            && m.dev() == marker.dev
            && m.ino() == marker.ino
            && m.len() == 0
    }) {
        fs::remove_file(&marker.path)?;
    }
    Ok(())
}

fn read_file(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.len() > max {
        return Err(io::Error::other("Expected a regular bounded file."));
    }
    let mut data = Vec::new();
    file.take(max + 1).read_to_end(&mut data)?;
    if data.len() as u64 > max {
        return Err(io::Error::other("File too large."));
    }
    Ok(data)
}

fn write_new(path: &Path, mut reader: impl Read, mode: u32) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing destination directory."))?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    io::copy(&mut reader, &mut f)?;
    f.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    f.as_file().sync_all()?;
    f.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InstallMode {
    StartNow,
    Stopped,
}

fn install(
    paths: &Paths,
    marker: &Path,
    tag: &str,
    digest: &str,
    source: impl Read,
    mode: InstallMode,
    mut manager: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<PathBuf> {
    paths.clean_install()?;
    if !marker.starts_with(&paths.home) {
        return Err(io::Error::other("Steam path outside home."));
    }
    let marker_parent = marker
        .parent()
        .ok_or_else(|| io::Error::other("Missing Steam path."))?;
    subtree(&paths.home, marker_parent, paths.uid, false)?;
    subtree(
        &paths.home,
        &paths.home.join("homebrew/plugins"),
        paths.uid,
        true,
    )?;
    subtree(&paths.home, paths.unit.parent().unwrap(), paths.uid, true)?;
    let state_parent = paths.data.parent().unwrap();
    subtree(&paths.home, state_parent, paths.uid, true)?;
    fs::DirBuilder::new().mode(0o700).create(&paths.data)?;
    let mut made_marker = None;
    let mut unit_created = false;
    let mut manager_touched = false;
    let mut start_attempted = false;
    let result = (|| {
        let mut bytes = Vec::new();
        source.take(MAX_BINARY + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BINARY || !is_x86_64_elf(&bytes) || sha(&bytes) != digest {
            return Err(io::Error::other(
                "The official executable failed size, architecture, or digest verification.",
            ));
        }
        write_new(&paths.data.join(FILE), bytes.as_slice(), 0o700)?;
        made_marker = track_marker(marker)?;
        let r = Receipt {
            tag: tag.into(),
            digest: digest.into(),
            marker: made_marker.clone(),
        };
        let write = write_new(
            &paths.data.join(RECEIPT),
            serde_json::to_vec(&r).map_err(io::Error::other)?.as_slice(),
            0o600,
        );
        write?;
        write_new(&paths.unit, UNIT_TEXT.as_bytes(), 0o644)?;
        unit_created = true;
        manager_touched = true;
        manager("daemon-reload")?;
        match mode {
            InstallMode::StartNow => {
                start_attempted = true;
                manager("enable-start")?;
            }
            InstallMode::Stopped => manager("verify-staged")?,
        }
        Ok(())
    })();
    if let Err(e) = result {
        if start_attempted && manager("disable-stop").is_err() {
            return Err(io::Error::other(format!(
                "{e} Service state is uncertain; retained the managed unit and files for safe removal."
            )));
        }
        if unit_created {
            fs::remove_file(&paths.unit)?;
        }
        if let Some(m) = &made_marker {
            undo_marker(paths, m)?;
        }
        for p in [FILE, RECEIPT] {
            match fs::remove_file(paths.data.join(p)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        fs::remove_dir(&paths.data)?;
        if manager_touched {
            manager("daemon-reload")?;
        }
        return Err(e);
    }
    Ok(paths.unit.clone())
}

fn uninstall(
    paths: &Paths,
    mut manager: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let r = paths.receipt()?;
    manager("disable-stop")?;
    fs::remove_file(&paths.unit)?;
    if let Err(e) = manager("daemon-reload") {
        if write_new(&paths.unit, UNIT_TEXT.as_bytes(), 0o644).is_ok() {
            let _ = manager("daemon-reload");
            return Err(io::Error::other(format!(
                "{e} Unit restored; remains stopped."
            )));
        }
        return Err(io::Error::other(format!(
            "{e} Could not restore unit; binary, receipt and marker were retained."
        )));
    }
    if let Some(m) = r.marker.as_ref() {
        undo_marker(paths, m)?;
    }
    fs::remove_file(paths.data.join(FILE))?;
    fs::remove_file(paths.data.join(RECEIPT))?;
    // Never delete unknown files or the user's homebrew settings/plug-ins.
    match fs::remove_dir(&paths.data) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {}
        Err(e) => return Err(e),
    }
    Ok(paths.unit.clone())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
    size: u64,
}

fn release_asset(r: &Release) -> io::Result<(&Asset, String)> {
    let tag = &r.tag_name;
    if !tag.starts_with('v')
        || tag.len() > 64
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(io::Error::other("Invalid upstream release tag."));
    }
    let expected = format!("{RELEASES}{tag}/{FILE}");
    let mut a = r.assets.iter().filter(|a| a.name == FILE);
    let first = a
        .next()
        .ok_or_else(|| io::Error::other("Missing Decky Linux x86_64 release asset."))?;
    if a.next().is_some()
        || first.browser_download_url != expected
        || !(64..=MAX_BINARY).contains(&first.size)
    {
        return Err(io::Error::other("Unexpected upstream asset."));
    }
    let h = first
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| io::Error::other("Upstream release has no valid SHA-256."))?;
    Ok((first, h.to_ascii_lowercase()))
}

fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn is_x86_64_elf(bytes: &[u8]) -> bool {
    bytes.len() >= 64 && &bytes[..6] == b"\x7fELF\x02\x01" && bytes[18..20] == [0x3e, 0]
}

fn download() -> io::Result<(String, String, tempfile::NamedTempFile)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent("SteamOS-Toolbox")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let mut meta = agent.get(API).call().map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    meta.body_mut()
        .as_reader()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err(io::Error::other("Release metadata too large."));
    }
    let r: Release = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    let (asset, digest) = release_asset(&r)?;
    let mut response = agent
        .get(&asset.browser_download_url)
        .call()
        .map_err(io::Error::other)?;
    let f = tempfile::NamedTempFile::new()?;
    {
        let mut write = f.as_file();
        let n = io::copy(
            &mut response.body_mut().as_reader().take(asset.size + 1),
            &mut write,
        )?;
        if n != asset.size {
            return Err(io::Error::other("Official asset length mismatch."));
        }
    }
    use std::io::{Seek, SeekFrom};
    f.as_file().seek(SeekFrom::Start(0))?;
    Ok((r.tag_name, digest, f))
}

#[derive(Debug)]
pub(crate) struct UnitState {
    pub loaded: bool,
    pub inactive: bool,
}
pub(crate) fn state(user: bool, unit: &str) -> io::Result<UnitState> {
    state_at("systemctl", user, unit)
}

fn trusted_state(user: bool, unit: &str) -> io::Result<UnitState> {
    state_at("/usr/bin/systemctl", user, unit)
}

fn state_at(executable: &str, user: bool, unit: &str) -> io::Result<UnitState> {
    let args = [
        "show",
        "--property=LoadState",
        "--property=ActiveState",
        unit,
    ];
    let (ok, out) = systemctl_at(executable, user, &args)?;
    let load = out.lines().find_map(|x| x.strip_prefix("LoadState="));
    let active = out.lines().find_map(|x| x.strip_prefix("ActiveState="));
    match load {
        Some("loaded") if ok && active.is_some() => Ok(UnitState {
            loaded: true,
            inactive: active == Some("inactive"),
        }),
        Some("not-found") if active == Some("inactive") => Ok(UnitState {
            loaded: false,
            inactive: true,
        }),
        _ => Err(io::Error::other("Cannot determine Decky service state.")),
    }
}
/// Migration data is writable only for our exact inactive user unit and
/// only after both legacy service registrations are absent.
pub(crate) fn state_migration_ready(home: &Path, uid: u32) -> io::Result<()> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let paths = Paths::new(home, &config, uid)?;
    check_migration_unit(&paths, false)
}

fn check_migration_unit(paths: &Paths, require_disabled: bool) -> io::Result<()> {
    migration_guard(paths, require_disabled, systemctl)
}

fn migration_guard(
    paths: &Paths,
    require_disabled: bool,
    read: impl Fn(bool, &[&str]) -> io::Result<(bool, String)>,
) -> io::Result<()> {
    paths.receipt()?;
    let show = |user, name| {
        read(
            user,
            &[
                "--no-ask-password",
                "--no-pager",
                "show",
                "--all",
                "--property=LoadState,ActiveState,SubState,MainPID,ControlPID,FragmentPath,DropInPaths,NeedDaemonReload,UnitFileState",
                name,
            ],
        )
    };
    let field = |text: &str, name: &str, expected: &str| {
        let mut hits = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(key, _)| *key == name);
        hits.next().is_some_and(|(_, value)| value == expected) && hits.next().is_none()
    };
    for user in [false, true] {
        let (_, legacy) = show(user, "plugin_loader.service")?;
        if !field(&legacy, "LoadState", "not-found")
            || !field(&legacy, "ActiveState", "inactive")
            || !field(&legacy, "FragmentPath", "")
            || !field(&legacy, "DropInPaths", "")
            || !field(&legacy, "UnitFileState", "")
            || !field(&legacy, "NeedDaemonReload", "no")
        {
            return Err(io::Error::other(
                "Retire the legacy Decky system and user units first; no service was changed.",
            ));
        }
    }
    let (ok, managed) = show(true, UNIT)?;
    if !ok
        || !field(&managed, "LoadState", "loaded")
        || !field(&managed, "ActiveState", "inactive")
        || !field(&managed, "SubState", "dead")
        || !field(&managed, "MainPID", "0")
        || !field(&managed, "ControlPID", "0")
        || !field(
            &managed,
            "FragmentPath",
            paths
                .unit
                .to_str()
                .ok_or_else(|| io::Error::other("Invalid user unit path."))?,
        )
        || !field(&managed, "DropInPaths", "")
        || !field(&managed, "NeedDaemonReload", "no")
        || (require_disabled && !field(&managed, "UnitFileState", "disabled"))
    {
        return Err(io::Error::other(
            "An exact stopped Toolbox-managed Decky unit is required.",
        ));
    }
    for user in [false, true] {
        let (ok, queue) = read(
            user,
            &[
                "--no-ask-password",
                "list-jobs",
                "--no-legend",
                "--no-pager",
                "--plain",
                "--full",
            ],
        )?;
        if !ok
            || queue
                .split_ascii_whitespace()
                .any(|s| s == UNIT || s == "plugin_loader.service")
        {
            return Err(io::Error::other("Cannot rule out queued Decky jobs."));
        }
    }
    Ok(())
}

fn control(action: &str) -> io::Result<()> {
    let args: &[&str] = match action {
        "daemon-reload" => &["daemon-reload"],
        "enable-start" => &["enable", "--now", UNIT],
        "disable-stop" => &["disable", "--now", UNIT],
        "start" => &["start", UNIT],
        "stop" => &["stop", UNIT],
        _ => return Err(io::Error::other("Invalid Decky service command.")),
    };
    let (ok, out) = systemctl(true, args)?;
    if !ok {
        return Err(io::Error::other(format!(
            "systemctl --user {action} failed: {}",
            out.trim()
        )));
    }
    if action == "enable-start" && !(systemctl(true, &["is-active", "--quiet", UNIT])?.0) {
        return Err(io::Error::other(
            "Decky user service did not remain active.",
        ));
    }
    Ok(())
}

fn systemctl(user: bool, args: &[&str]) -> io::Result<(bool, String)> {
    systemctl_at("/usr/bin/systemctl", user, args)
}

pub(crate) fn systemctl_at(
    executable: &str,
    user: bool,
    args: &[&str],
) -> io::Result<(bool, String)> {
    systemctl_run(executable, user, args, false)
}

pub(crate) fn systemctl_clean_system(args: &[&str]) -> io::Result<(bool, String)> {
    systemctl_run("/usr/bin/systemctl", false, args, true)
}

fn systemctl_run(
    executable: &str,
    user: bool,
    args: &[&str],
    clean: bool,
) -> io::Result<(bool, String)> {
    let mut command = Command::new(executable);
    if clean {
        command.env_clear();
    }
    let mut child = command
        .arg(if user { "--user" } else { "--system" })
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let pipe = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("No systemctl output."))?;
    let reader = thread::spawn(move || {
        let mut s = String::new();
        pipe.take(8193).read_to_string(&mut s).map(|_| s)
    });
    let end = Instant::now() + Duration::from_secs(25);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other("systemctl did not complete."));
            }
        }
    };
    while !reader.is_finished() && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    if !reader.is_finished() {
        return Err(io::Error::other("systemctl output timed out."));
    }
    let s = reader
        .join()
        .map_err(|_| io::Error::other("systemctl reader failed."))??;
    if s.len() > 8192 {
        return Err(io::Error::other("systemctl output too large."));
    }
    Ok((status.success(), s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Paths, PathBuf, Vec<u8>, String) {
        let temp = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let home = temp.path();
        let paths = Paths::new(home, &home.join(".config"), uid).unwrap();
        let steam = home.join("Steam");
        fs::create_dir(&steam).unwrap();
        let marker = steam.join(".cef-enable-remote-debugging");
        let mut bytes = vec![0; 128];
        bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
        bytes[18] = 0x3e;
        let digest = sha(&bytes);
        (temp, paths, marker, bytes, digest)
    }

    #[test]
    fn stopped_migration_and_backout_use_no_executable_or_real_service_manager() {
        use crate::decky_retirement::user::{Change, tests::move_fixture};
        let (_dir, paths, marker, bytes, digest) = fixture();
        let home = &paths.home;
        let old = home.join(".config/systemd/user/plugin_loader.service");
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        let text = "[Unit]\nDescription=Decky Loader\n[Service]\nType=simple\nExecStart=%h/homebrew/services/PluginLoader\n[Install]\nWantedBy=default.target\n";
        fs::write(&old, text).unwrap();
        let saved = move_fixture(home, Change::Park).unwrap();
        let read = |user: bool, args: &[&str]| -> io::Result<(bool, String)> {
            if args.contains(&"list-jobs") {
                return Ok((true, String::new()));
            }
            assert!(args.contains(&"show"));
            let common = "ActiveState=inactive\nNeedDaemonReload=no\nDropInPaths=\n";
            if !user || args.last() == Some(&"plugin_loader.service") {
                return Ok((
                    false,
                    format!("{common}LoadState=not-found\nUnitFileState=\nFragmentPath=\n"),
                ));
            }
            Ok((
                true,
                format!(
                    "{common}LoadState=loaded\nSubState=dead\nMainPID=0\nControlPID=0\nUnitFileState=disabled\nFragmentPath={}\n",
                    paths.unit.display()
                ),
            ))
        };
        let ready = || migration_guard(&paths, true, read);
        install(
            &paths,
            &marker,
            "v1.2.3",
            &digest,
            bytes.as_slice(),
            InstallMode::Stopped,
            |act| match act {
                "daemon-reload" => Ok(()),
                "verify-staged" => ready(),
                _ => panic!("Unexpected service action {act}"),
            },
        )
        .unwrap();
        assert!(move_fixture(home, Change::Restore).is_err());
        assert!(
            migration_guard(&paths, true, |user, args| {
                if args.contains(&"list-jobs") {
                    Ok((true, format!("1 {UNIT} start waiting")))
                } else {
                    read(user, args)
                }
            })
            .is_err()
        );
        crate::clover::exercise_decky_data(home, paths.uid, ready);
        uninstall(&paths, |action| {
            assert!(matches!(action, "disable-stop" | "daemon-reload"));
            Ok(())
        })
        .unwrap();
        assert!(!marker.exists());
        assert_eq!(move_fixture(home, Change::Restore).unwrap(), old);
        assert!(!saved.exists());
        assert_eq!(fs::read_to_string(old).unwrap(), text);
    }

    #[test]
    fn completes_user_install_and_uninstall_without_touching_plugins_or_prior_marker() {
        for preexisting in [false, true] {
            let (_home, paths, marker, binary, digest) = fixture();
            if preexisting {
                fs::write(&marker, b"existing").unwrap();
            }
            let mut calls = Vec::new();
            install(
                &paths,
                &marker,
                "v1.2.3",
                &digest,
                binary.as_slice(),
                InstallMode::StartNow,
                |act| {
                    calls.push(act.to_owned());
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(calls, ["daemon-reload", "enable-start"]);
            let config = fs::read_to_string(&paths.unit).unwrap();
            assert!(config.contains("NoNewPrivileges=yes") && !config.contains("User=root"));
            assert_eq!(fs::read(paths.data.join(FILE)).unwrap(), binary);
            let unrelated = paths.home.join("homebrew/plugins/fixture");
            fs::write(&unrelated, b"keep").unwrap();
            uninstall(&paths, |_| Ok(())).unwrap();
            assert_eq!(marker.exists(), preexisting);
            if preexisting {
                assert_eq!(fs::read(&marker).unwrap(), b"existing");
            }
            assert!(!paths.unit.exists() && !paths.data.exists());
            assert_eq!(fs::read(unrelated).unwrap(), b"keep");
        }
    }

    #[test]
    fn staged_install_never_starts_and_leaves_data_for_migration() {
        for verify_ok in [true, false] {
            let (_home, paths, marker, binary, digest) = fixture();
            let data = paths.home.join("homebrew/data");
            fs::create_dir_all(&data).unwrap();
            fs::write(data.join("existing"), b"keep").unwrap();
            let mut calls = Vec::new();
            let result = install(
                &paths,
                &marker,
                "v1.2.3",
                &digest,
                binary.as_slice(),
                InstallMode::Stopped,
                |action| {
                    calls.push(action.to_owned());
                    if !verify_ok && action == "verify-staged" {
                        Err(io::Error::other("Systemd did not verify a disabled unit."))
                    } else {
                        Ok(())
                    }
                },
            );
            assert_eq!(result.is_ok(), verify_ok);
            assert_eq!(paths.receipt().is_ok(), verify_ok);
            assert_eq!(marker.exists(), verify_ok);
            let mut expected = vec!["daemon-reload", "verify-staged"];
            if !verify_ok {
                expected.push("daemon-reload");
            }
            assert_eq!(calls, expected);
            assert_eq!(fs::read(data.join("existing")).unwrap(), b"keep");
            assert!(!paths.home.join("homebrew/settings").exists());
        }
    }

    #[test]
    fn rolls_back_failed_start_and_rejects_modified_unit_or_release_url() {
        let (_home, paths, marker, binary, digest) = fixture();
        let result = install(
            &paths,
            &marker,
            "v1.2.3",
            &digest,
            binary.as_slice(),
            InstallMode::StartNow,
            |act| {
                if act == "enable-start" {
                    Err(io::Error::other("start failed"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err());
        assert!(!paths.unit.exists() && !paths.data.exists() && !marker.exists());
        install(
            &paths,
            &marker,
            "v1.2.3",
            &digest,
            binary.as_slice(),
            InstallMode::StartNow,
            |_| Ok(()),
        )
        .unwrap();
        fs::write(&paths.unit, "foreign unit").unwrap();
        assert!(uninstall(&paths, |_| panic!("must not control changed unit")).is_err());
        let r = Release {
            tag_name: "v1.2.3".into(),
            assets: vec![Asset {
                name: FILE.into(),
                browser_download_url: "https://elsewhere.example/PluginLoader".into(),
                size: 128,
                digest: Some(format!("sha256:{digest}")),
            }],
        };
        assert!(release_asset(&r).is_err());
    }

    #[test]
    fn retains_recoverable_state_if_systemd_cannot_rollback() {
        let (_home, paths, marker, binary, digest) = fixture();
        let result = install(
            &paths,
            &marker,
            "v1.2.3",
            &digest,
            binary.as_slice(),
            InstallMode::StartNow,
            |act| {
                if matches!(act, "enable-start" | "disable-stop") {
                    Err(io::Error::other("service state uncertain"))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert!(result.to_string().contains("retained"));
        assert!(paths.receipt().is_ok());
        assert!(marker.exists());
        uninstall(&paths, |_| Ok(())).unwrap();
        assert!(!marker.exists());
    }
}
