//! Official Windows launchers in separate, reversible user Wine prefixes or export-only.
use crate::safe_fs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const UBISOFT_INSTALLER: &str =
    "https://static3.cdn.ubi.com/orbit/launcher_installer/UbisoftConnectInstaller.exe";
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const EPIC_INSTALLER: &str = "https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncherInstaller.exe";
const BATTLENET_INSTALLER: &str = "https://downloader.battle.net//download/getInstallerForGame?os=win&gameProgram=BATTLENET_APP&version=Live";
const BATTLENET_CDN_DIR: &str = "https://downloader.battle.net/download/installer/win/";
const BATTLENET_EXE_PATHS: [&str; 2] = [
    "drive_c/Program Files (x86)/Battle.net/Battle.net Launcher.exe",
    "drive_c/Program Files/Battle.net/Battle.net Launcher.exe",
];
const EPIC_CDN_DIR: &str =
    "https://epicgames-download1.akamaized.net/Builds/UnrealEngineLauncher/Installers/Windows/";
const UBISOFT_EXE_PATHS: [&str; 2] = [
    "drive_c/Program Files (x86)/Ubisoft/Ubisoft Game Launcher/UbisoftConnect.exe",
    "drive_c/Program Files/Ubisoft/Ubisoft Game Launcher/UbisoftConnect.exe",
];

const EPIC_EXE_PATHS: [&str; 2] = [
    "drive_c/Program Files (x86)/Epic Games/Launcher/Portal/Binaries/Win64/EpicGamesLauncher.exe",
    "drive_c/Program Files/Epic Games/Launcher/Portal/Binaries/Win64/EpicGamesLauncher.exe",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Ubisoft,
    Epic,
    BattleNet,
}

impl Vendor {
    pub const ALL: [Self; 3] = [Self::Ubisoft, Self::Epic, Self::BattleNet];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ubisoft => "Ubisoft Connect",
            Self::Epic => "Epic Games",
            Self::BattleNet => "Battle.net",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Ubisoft => "ubisoft-connect",
            Self::Epic => "epic-games",
            Self::BattleNet => "battle-net",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Ubisoft => UBISOFT_INSTALLER,
            Self::Epic => EPIC_INSTALLER,
            Self::BattleNet => BATTLENET_INSTALLER,
        }
    }

    fn receipt(self) -> &'static str {
        match self {
            Self::Ubisoft => "toolbox-ubisoft.json", // Retain existing prefixes.
            Self::Epic => "toolbox-epic.json",
            Self::BattleNet => "toolbox-battlenet.json",
        }
    }

    fn executables(self) -> &'static [&'static str] {
        match self {
            Self::Ubisoft => &UBISOFT_EXE_PATHS,
            Self::Epic => &EPIC_EXE_PATHS,
            Self::BattleNet => &BATTLENET_EXE_PATHS,
        }
    }

    fn permits_redirect(self, url: &str) -> bool {
        match self {
            Self::Ubisoft => false,
            Self::Epic => {
                let Some((path, query)) = url
                    .strip_prefix(EPIC_CDN_DIR)
                    .and_then(|rest| rest.split_once("?launcherfilename="))
                else {
                    return false;
                };
                path == query
                    && path
                        .strip_prefix("EpicInstaller-")
                        .and_then(|name| name.strip_suffix(".exe"))
                        .is_some_and(dotted_version)
            }
            Self::BattleNet => url
                .strip_prefix(BATTLENET_CDN_DIR)
                .and_then(|rest| rest.strip_suffix("/Battle.net-Setup.exe"))
                .is_some_and(dotted_version),
        }
    }
}

fn dotted_version(ver: &str) -> bool {
    ver.len() <= 64
        && !ver.is_empty()
        && ver
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub vendor: Vendor,
    pub op: Operation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Install,
    Export,
    Launch,
    Remove,
    Restore,
}

#[derive(Debug)]
pub enum Installed {
    None,
    Partial,
    Ready,
    Parked,
}

impl Request {
    pub fn parse(action: &str) -> Result<Self, &'static str> {
        let (vendor, op) = action.split_once('-').ok_or("Unknown launcher action.")?;
        let vendor = match vendor {
            "ubisoft" => Vendor::Ubisoft,
            "epic" => Vendor::Epic,
            "battlenet" => Vendor::BattleNet,
            _ => return Err("Unknown launcher vendor."),
        };
        let op = match op {
            "install" => Operation::Install,
            "export-installer" => Operation::Export,
            "launch" => Operation::Launch,
            "remove" => Operation::Remove,
            "restore" => Operation::Restore,
            _ => return Err("Unknown launcher operation."),
        };
        Ok(Self { vendor, op })
    }

    pub fn describe(self, en: bool) -> String {
        let name = self.vendor.name();
        match (self.op, en) {
            (Operation::Install, false) => format!(
                "从 {name} 官方下载 Windows 安装器，在独立 Wine 前缀运行。需已有可用 Wine 与桌面会话；不会代为登录或安装游戏。"
            ),
            (Operation::Install, true) => format!(
                "Download the official Windows installer for {name} and run it with Wine in a dedicated prefix. Requires working Wine and a desktop session; does not sign in or install games."
            ),
            (Operation::Export, false) => format!(
                "只下载并保存 {name} 官方 Windows 安装器与 SHA-256。不需要系统 Wine，不会启动或安装。可在 Bottles Flatpak 内选择独立容器手动运行；下载的摘要不代表厂商签名。"
            ),
            (Operation::Export, true) => format!(
                "Save the official {name} Windows installer and its SHA-256 without running it or requiring system Wine. Use a separate bottle in Bottles Flatpak to run it manually. The digest is not a vendor signature."
            ),
            (Operation::Launch, false) => {
                format!("启动工具箱管理的 {name}，不使用其他 Wine 前缀。")
            }
            (Operation::Launch, true) => {
                format!("Open the Toolbox-managed {name} in its dedicated prefix.")
            }
            (Operation::Remove, false) => format!(
                "关闭 Wine 后把工具箱管理的 {name} 前缀移入备份，不删除游戏、存档或任何外部目录。"
            ),
            (Operation::Remove, true) => format!(
                "After closing Wine, park only the Toolbox-managed {name} prefix as a backup. Do not delete games, saves, or external directories."
            ),
            (Operation::Restore, false) => format!("恢复已移出的 {name} 前缀，不覆盖已有安装。"),
            (Operation::Restore, true) => format!(
                "Restore the parked {name} prefix without overwriting an existing installation."
            ),
        }
    }

    pub fn execute(self, cancel: &AtomicBool) -> io::Result<PathBuf> {
        let paths = Paths::for_user(self.vendor)?;
        let _lock = paths.lock(matches!(self.op, Operation::Install | Operation::Export))?;
        match self.op {
            Operation::Install => {
                cancel_check(cancel)?;
                paths.check_new()?;
                wine_ready()?;
                let (installer, sha) = download(self.vendor, cancel)?;
                cancel_check(cancel)?;
                paths.install(&sha, installer.as_ref(), |prefix, file| {
                    let child = wine_command(prefix, file).spawn()?;
                    finish(child, cancel, Duration::from_secs(1200))
                })
            }
            Operation::Export => {
                cancel_check(cancel)?;
                let (installer, sha) = download(self.vendor, cancel)?;
                paths.export_installer(&sha, installer.as_ref(), cancel)
            }
            Operation::Launch => {
                let exe = paths.launch_path()?;
                wine_ready()?;
                let mut child = wine_command(&paths.active.join("pfx"), &exe).spawn()?;
                let end = Instant::now() + Duration::from_millis(600);
                loop {
                    match child.try_wait()? {
                        Some(rc) if rc.success() => return Ok(exe),
                        Some(rc) => {
                            return Err(io::Error::other(format!(
                                "{} exited with {rc}.",
                                self.vendor.name()
                            )));
                        }
                        None if Instant::now() < end => thread::sleep(Duration::from_millis(20)),
                        None => break,
                    }
                }
                thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(exe)
            }
            Operation::Remove | Operation::Restore => {
                require_wine_idle()?;
                if self.op == Operation::Remove {
                    paths.park()
                } else {
                    paths.restore()
                }
            }
        }
    }
}

pub fn inspect(vendor: Vendor) -> io::Result<Installed> {
    Paths::for_user(vendor)?.status()
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    vendor: String,
    source: String,
    sha256: String,
}

struct Paths {
    vendor: Vendor,
    home: PathBuf,
    base: PathBuf,
    active: PathBuf,
    parked: PathBuf,
    uid: u32,
}
impl Paths {
    fn for_user(vendor: Vendor) -> io::Result<Self> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other("Run the Toolbox as a regular user."));
        }
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("Absolute HOME required."))?
            .canonicalize()?;
        Ok(Self::new(home, uid, vendor))
    }
    fn new(home: PathBuf, uid: u32, vendor: Vendor) -> Self {
        let base = home.join(".local/share/steamos-toolbox/launchers");
        Self {
            vendor,
            home,
            active: base.join(vendor.id()),
            parked: base.join(format!("{}-backup", vendor.id())),
            base,
            uid,
        }
    }
    fn parent(&self, create: bool) -> io::Result<()> {
        checked_dir(&self.home, self.uid)?;
        let mut cursor = self.home.clone();
        for c in self
            .base
            .strip_prefix(&self.home)
            .map_err(io::Error::other)?
            .components()
        {
            let Component::Normal(n) = c else {
                return Err(io::Error::other("Invalid launcher data location."));
            };
            cursor.push(n);
            if create {
                match fs::DirBuilder::new().mode(0o700).create(&cursor) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
            checked_dir(&cursor, self.uid)?;
        }
        Ok(())
    }
    fn lock(&self, create: bool) -> io::Result<fs::File> {
        self.parent(create)?;
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.base.join(format!(".{}.lock", self.vendor.id())))?;
        let meta = lock.metadata()?;
        if !meta.is_file()
            || meta.uid() != self.uid
            || meta.nlink() != 1
            || meta.mode() & 0o077 != 0
        {
            return Err(io::Error::other("Invalid launcher lock file."));
        }
        use std::os::fd::AsRawFd;
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(lock)
    }

    fn status(&self) -> io::Result<Installed> {
        match self.parent(false) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Installed::None),
            Err(e) => return Err(e),
        }
        if exists(&self.active)? {
            self.receipt(&self.active)?;
            return match self.discover(&self.active) {
                Ok(_) => Ok(Installed::Ready),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Installed::Partial),
                Err(e) => Err(e),
            };
        }
        if exists(&self.parked)? {
            self.receipt(&self.parked)?;
            return Ok(Installed::Parked);
        }
        Ok(Installed::None)
    }
    fn check_new(&self) -> io::Result<()> {
        match self.parent(false) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        if exists(&self.active)? {
            return Err(io::Error::other(
                "An installation already exists; nothing will be overwritten.",
            ));
        }
        Ok(())
    }
    fn receipt(&self, p: &Path) -> io::Result<()> {
        checked_dir(p, self.uid)?;
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(p.join(self.vendor.receipt()))?;
        if !f.metadata()?.is_file() {
            return Err(io::Error::other("Missing regular launcher receipt."));
        }
        let mut b = Vec::new();
        f.take(4097).read_to_end(&mut b)?;
        if b.len() > 4096 {
            return Err(io::Error::other("Invalid launcher receipt."));
        }
        let r: Receipt = serde_json::from_slice(&b).map_err(io::Error::other)?;
        if r.vendor != self.vendor.id()
            || r.source != self.vendor.source()
            || r.sha256.len() != 64
            || !r.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(io::Error::other(
                "Not a Toolbox-managed installation for the selected launcher.",
            ));
        }
        Ok(())
    }
    fn install(
        &self,
        digest: &str,
        file: &Path,
        execute: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<PathBuf> {
        self.parent(true)?;
        self.check_new()?;
        fs::DirBuilder::new().mode(0o700).create(&self.active)?;
        let prefix = self.active.join("pfx");
        let receipt = Receipt {
            vendor: self.vendor.id().into(),
            source: self.vendor.source().into(),
            sha256: digest.into(),
        };
        let setup = (|| {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(self.active.join(self.vendor.receipt()))?;
            serde_json::to_writer(&mut f, &receipt).map_err(io::Error::other)?;
            f.sync_all()?;
            fs::DirBuilder::new().mode(0o700).create(&prefix)?;
            Ok::<(), io::Error>(())
        })();
        if let Err(error) = setup {
            let _ = fs::remove_file(self.active.join(self.vendor.receipt()));
            let _ = fs::remove_dir(&prefix);
            let _ = fs::remove_dir(&self.active);
            return Err(error);
        }
        execute(&prefix, file).map_err(|e| {
            io::Error::other(format!(
                "{e} The partial managed prefix was kept; park it before reinstalling."
            ))
        })?;
        self.discover(&self.active)
            .map_err(|e| io::Error::other(format!("{e} The installation was not confirmed.")))
    }
    fn export_installer(
        &self,
        digest: &str,
        installer: &Path,
        cancel: &AtomicBool,
    ) -> io::Result<PathBuf> {
        cancel_check(cancel)?;
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(io::Error::other("Invalid installer digest."));
        }
        self.parent(false)?;
        let name = format!("{}-installer", self.vendor.id());
        let target = self.base.join(format!("{name}-{digest}"));
        let filename = format!("{name}.exe");
        let draft = tempfile::Builder::new()
            .prefix(".installer-export-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&self.base)?;
        let mut input = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(installer)?;
        let meta = input.metadata()?;
        if !meta.is_file()
            || meta.uid() != self.uid
            || meta.nlink() != 1
            || meta.mode() & 0o077 != 0
            || meta.len() > MAX_DOWNLOAD
            || !is_pe(&input)?
        {
            return Err(io::Error::other(
                "The export source is not a private, staged Windows installer.",
            ));
        }
        input.seek(SeekFrom::Start(0))?;
        let mut output = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(draft.path().join(&filename))?;
        let mut hash = Sha256::new();
        let mut buf = [0u8; 65536];
        let mut total = 0;
        loop {
            cancel_check(cancel)?;
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_DOWNLOAD {
                return Err(io::Error::other("The installer exceeded the export limit."));
            }
            hash.update(&buf[..n]);
            output.write_all(&buf[..n])?;
        }
        if format!("{:x}", hash.finalize()) != digest {
            return Err(io::Error::other(
                "The staged installer digest changed; nothing was exported.",
            ));
        }
        output.sync_all()?;
        let mut receipt = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(draft.path().join(format!("{filename}.sha256")))?;
        writeln!(receipt, "{digest}  {filename}")?;
        receipt.sync_all()?;
        fs::File::open(draft.path())?.sync_all()?;
        cancel_check(cancel)?;
        safe_fs::rename_new(draft.path(), &target)?;
        fs::File::open(&self.base)?.sync_all()?;
        Ok(target.join(filename))
    }
    fn discover(&self, root: &Path) -> io::Result<PathBuf> {
        let prefix = root.join("pfx");
        checked_dir(&prefix, self.uid)?;
        for rel in self.vendor.executables() {
            let mut path = prefix.clone();
            let mut components = Path::new(rel).components().peekable();
            let mut missing = false;
            while let Some(Component::Normal(part)) = components.next() {
                path.push(part);
                if components.peek().is_some() {
                    match checked_dir(&path, self.uid) {
                        Ok(()) => {}
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {
                            missing = true;
                            break;
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            if missing {
                continue;
            }
            match fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
            {
                Ok(f)
                    if f.metadata()
                        .is_ok_and(|m| m.is_file() && m.uid() == self.uid)
                        && is_pe(&f)? =>
                {
                    return Ok(path);
                }
                Ok(_) => {
                    return Err(io::Error::other(
                        "Launcher is not a regular Windows executable owned by this user.",
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "{} was not found in the managed prefix.",
                self.vendor.name()
            ),
        ))
    }
    fn launch_path(&self) -> io::Result<PathBuf> {
        self.parent(false)?;
        self.receipt(&self.active)?;
        self.discover(&self.active)
    }
    fn park(&self) -> io::Result<PathBuf> {
        self.parent(false)?;
        self.receipt(&self.active)?;
        safe_fs::rename_new(&self.active, &self.parked)?;
        Ok(self.parked.clone())
    }
    fn restore(&self) -> io::Result<PathBuf> {
        self.parent(false)?;
        self.receipt(&self.parked)?;
        safe_fs::rename_new(&self.parked, &self.active)?;
        Ok(self.active.clone())
    }
}

fn exists(p: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
fn checked_dir(p: &Path, uid: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "The launcher must use real directories owned by the current user.",
        ));
    }
    Ok(())
}
fn cancel_check(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled."))
    } else {
        Ok(())
    }
}
fn is_pe(mut r: impl Read + Seek) -> io::Result<bool> {
    let mut head = [0; 64];
    match r.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(e) => return Err(e),
    }
    if &head[..2] != b"MZ" {
        return Ok(false);
    }
    let offset = u32::from_le_bytes(head[60..64].try_into().unwrap());
    if !(64..=65536).contains(&offset) {
        return Ok(false);
    }
    let mut signature = [0; 6];
    r.seek(SeekFrom::Start(offset.into()))?;
    match r.read_exact(&mut signature) {
        Ok(()) => Ok(&signature[..4] == b"PE\0\0"
            && matches!(
                u16::from_le_bytes([signature[4], signature[5]]),
                0x14c | 0x8664
            )),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

fn download(vendor: Vendor, cancel: &AtomicBool) -> io::Result<(tempfile::TempPath, String)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(480)))
        .timeout_recv_body(Some(Duration::from_secs(420)))
        .user_agent("SteamOS-Toolbox")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let mut response = agent
        .get(vendor.source())
        .call()
        .map_err(io::Error::other)?;
    if response.status().is_redirection() {
        cancel_check(cancel)?;
        let target = response
            .headers()
            .get("location")
            .and_then(|header| header.to_str().ok())
            .filter(|url| vendor.permits_redirect(url))
            .ok_or_else(|| io::Error::other("Unrecognized launcher installer redirect."))?
            .to_owned();
        response = agent
            .get(target.as_str())
            .call()
            .map_err(io::Error::other)?;
    }
    if response.status() != 200 {
        return Err(io::Error::other(
            "The vendor did not return a complete installer.",
        ));
    }
    stage_installer(response.body_mut().as_reader(), cancel)
}

fn stage_installer(
    mut reader: impl Read,
    cancel: &AtomicBool,
) -> io::Result<(tempfile::TempPath, String)> {
    let mut file = tempfile::Builder::new()
        .prefix("toolbox-launcher-")
        .suffix(".exe")
        .tempfile()?;
    let mut buf = [0u8; 65536];
    let mut total = 0;
    let mut hash = Sha256::new();
    loop {
        cancel_check(cancel)?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_DOWNLOAD {
            return Err(io::Error::other(
                "The installer exceeded the download limit.",
            ));
        }
        file.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
    file.flush()?;
    file.as_file_mut().seek(SeekFrom::Start(0))?;
    if !is_pe(file.as_file_mut())? {
        return Err(io::Error::other(
            "The vendor did not return a valid Windows installer.",
        ));
    }
    Ok((file.into_temp_path(), format!("{:x}", hash.finalize())))
}

fn wine_command(prefix: &Path, file: &Path) -> Command {
    let mut c = Command::new("wine");
    c.arg(file)
        .env("WINEPREFIX", prefix)
        .env_remove("WINEARCH")
        .env_remove("WINESERVER")
        .env_remove("WINELOADER")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    c
}

fn wine_ready() -> io::Result<()> {
    let mut c = Command::new("wine");
    let child = c
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| {
            io::Error::other(format!(
                "A working system Wine runtime is required for this action: {e}"
            ))
        })?;
    finish(child, &AtomicBool::new(false), Duration::from_secs(5))
}

fn finish(mut child: Child, cancel: &AtomicBool, dur: Duration) -> io::Result<()> {
    let end = Instant::now() + dur;
    loop {
        let status = child.try_wait();
        match status {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(io::Error::other(format!("Wine exited with {s}."))),
            Ok(None) if Instant::now() < end && !cancel.load(Ordering::Relaxed) => {
                thread::sleep(Duration::from_millis(30))
            }
            _ => {
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGTERM);
                }
                thread::sleep(Duration::from_millis(150));
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.wait();
                if let Err(e) = status {
                    return Err(e);
                }
                cancel_check(cancel)?;
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Wine operation timed out.",
                ));
            }
        }
    }
}

fn require_wine_idle() -> io::Result<()> {
    let uid = unsafe { libc::geteuid() };
    for e in fs::read_dir("/proc")? {
        let e = e?;
        if !e
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        match fs::symlink_metadata(e.path()) {
            Ok(meta) if meta.uid() == uid => {}
            Ok(_) => continue,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        }
        let name = match fs::read_to_string(e.path().join("comm")) {
            Ok(n) => n.to_ascii_lowercase(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let name = name.trim();
        if matches!(
            name,
            "wine" | "wine64" | "wine-preloader" | "wine64-preloader" | "wineserver"
        ) || name.starts_with("wineserver")
            || name.starts_with("ubisoftconnect")
            || name.starts_with("epicgameslaunch")
            || name.starts_with("battle.net")
        {
            return Err(io::Error::other(
                "Close the launcher and active Wine processes before moving its prefix.",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pe_fixture() -> Vec<u8> {
        let mut p = vec![0u8; 128];
        p[..2].copy_from_slice(b"MZ");
        p[60] = 64;
        p[64..68].copy_from_slice(b"PE\0\0");
        p[68..70].copy_from_slice(&0x14cu16.to_le_bytes());
        p
    }
    #[test]
    fn install_park_restore_and_no_clobber_work_on_isolated_prefix() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::new(
            home.path().to_owned(),
            unsafe { libc::geteuid() },
            Vendor::Ubisoft,
        );
        let data = pe_fixture();
        let testfile = home.path().join("fixture.exe");
        let digest = format!("{:x}", Sha256::digest(&data));
        fs::write(&testfile, &data).unwrap();
        let exe = paths
            .install(&digest, &testfile, |p, f| {
                assert_eq!(f, testfile);
                let exe = p.join(UBISOFT_EXE_PATHS[0]);
                fs::create_dir_all(exe.parent().unwrap())?;
                fs::write(exe, &data)
            })
            .unwrap();
        assert!(matches!(paths.status().unwrap(), Installed::Ready));
        assert!(paths.check_new().is_err());
        assert_eq!(exe, paths.launch_path().unwrap());
        paths.park().unwrap();
        assert!(matches!(paths.status().unwrap(), Installed::Parked));
        paths.restore().unwrap();
        assert_eq!(fs::read(exe).unwrap(), data);
    }
    #[test]
    fn partial_prefix_is_preserved_and_symlink_launchers_never_followed() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::new(
            home.path().to_owned(),
            unsafe { libc::geteuid() },
            Vendor::Ubisoft,
        );
        let data = pe_fixture();
        let file = home.path().join("host.exe");
        fs::write(&file, &data).unwrap();
        let digest = format!("{:x}", Sha256::digest(&data));
        assert!(
            paths
                .install(&digest, &file, |_, _| Err(io::Error::other(
                    "mock install cancelled"
                )))
                .is_err()
        );
        assert!(matches!(paths.status().unwrap(), Installed::Partial));
        let exe = paths.active.join("pfx").join(UBISOFT_EXE_PATHS[0]);
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&file, &exe).unwrap();
        assert!(paths.launch_path().is_err());
        assert_eq!(fs::read(&file).unwrap(), data);
    }
    #[test]
    fn vendor_redirects_allow_only_the_observed_https_distribution_shapes() {
        let epic = format!(
            "{EPIC_CDN_DIR}EpicInstaller-20.3.3.exe?launcherfilename=EpicInstaller-20.3.3.exe"
        );
        let battle = format!("{BATTLENET_CDN_DIR}1.0.69/Battle.net-Setup.exe");
        assert!(Vendor::Epic.permits_redirect(&epic));
        assert!(Vendor::BattleNet.permits_redirect(&battle));
        assert!(!Vendor::Epic.permits_redirect(&battle));
        assert!(!Vendor::Ubisoft.permits_redirect(&epic));
        let malicious = [
            epic.replace(".net/", ".net.evil.test/"),
            epic.replace("https://", "http://"),
            epic.replace("20.3.3.exe?", "..%2f20.3.3.exe?"),
            format!("{epic}&extra=yes"),
            battle.replace("1.0.69", "1..69"),
            format!("{battle}?name=foo"),
            battle.replace("https://", "https://bad@"),
        ];
        for url in malicious {
            assert!(!Vendor::Epic.permits_redirect(&url));
            assert!(!Vendor::BattleNet.permits_redirect(&url));
        }
    }

    #[test]
    fn vendor_prefixes_are_independent_and_retry_keeps_parked_data() {
        let home = tempfile::tempdir().unwrap();
        let data = pe_fixture();
        let digest = format!("{:x}", Sha256::digest(&data));
        let mut prefixes = Vec::new();
        for vendor in Vendor::ALL {
            let paths = Paths::new(home.path().to_owned(), unsafe { libc::geteuid() }, vendor);
            let lock = paths.lock(true).unwrap();
            assert!(paths.lock(false).is_err());
            let exe = paths
                .install(&digest, Path::new("fixture.exe"), |p, _| {
                    let exe = p.join(vendor.executables()[0]);
                    fs::create_dir_all(exe.parent().unwrap())?;
                    fs::write(exe, &data)
                })
                .unwrap();
            assert!(matches!(paths.status().unwrap(), Installed::Ready));
            assert!(!prefixes.contains(&exe));
            prefixes.push(exe);
            let parked = paths.park().unwrap();
            paths.check_new().unwrap();
            let marker = parked.join("kept");
            fs::write(&marker, b"original").unwrap();
            assert!(
                paths
                    .install(&digest, Path::new("fixture.exe"), |_, _| Err(
                        io::Error::other("mock retry fails")
                    ))
                    .is_err()
            );
            assert!(paths.park().is_err());
            assert!(paths.restore().is_err());
            assert_eq!(fs::read(marker).unwrap(), b"original");
            drop(lock);
            assert!(paths.lock(false).is_ok());
        }
    }

    #[test]
    fn staged_installer_validates_format_digest_and_cancellation() {
        let p = pe_fixture();
        let ok = AtomicBool::new(false);
        let (filename, hash) = stage_installer(p.as_slice(), &ok).unwrap();
        assert_eq!(hash, format!("{:x}", Sha256::digest(&p)));
        assert_eq!(fs::read(&filename).unwrap(), p);
        assert!(stage_installer(b"<html>unexpected response</html>".as_slice(), &ok).is_err());
        assert_eq!(
            stage_installer(p.as_slice(), &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn export_only_keeps_exact_installer_private_and_never_creates_a_prefix() {
        let home = tempfile::tempdir().unwrap();
        let data = pe_fixture();
        let cancel = AtomicBool::new(false);
        let (installer, digest) = stage_installer(data.as_slice(), &cancel).unwrap();
        for vendor in Vendor::ALL {
            let paths = Paths::new(home.path().into(), unsafe { libc::geteuid() }, vendor);
            let _lock = paths.lock(true).unwrap();
            assert!(
                paths
                    .export_installer(&"0".repeat(64), installer.as_ref(), &cancel)
                    .is_err()
            );
            assert!(
                paths
                    .export_installer(&digest, installer.as_ref(), &AtomicBool::new(true))
                    .is_err()
            );
            let path = paths
                .export_installer(&digest, installer.as_ref(), &cancel)
                .unwrap();
            assert_eq!(fs::read(&path).unwrap(), data);
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
            assert_eq!(
                fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777,
                0o700
            );
            let name = path.file_name().unwrap().to_str().unwrap();
            assert_eq!(
                fs::read_to_string(path.with_extension("exe.sha256")).unwrap(),
                format!("{digest}  {name}\n")
            );
            assert!(
                paths
                    .export_installer(&digest, installer.as_ref(), &cancel)
                    .is_err()
            );
            assert!(matches!(paths.status().unwrap(), Installed::None));
            assert!(!paths.active.exists() && !paths.parked.exists());
            assert!(!fs::read_dir(&paths.base).unwrap().any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".installer-export-")
            }));
        }
    }

    #[test]
    #[ignore = "downloads installers from the public URLs; does not run them"]
    fn live_epic_and_battlenet_installer_downloads() {
        for vendor in [Vendor::Epic, Vendor::BattleNet] {
            let (path, hash) = download(vendor, &AtomicBool::new(false))
                .unwrap_or_else(|err| panic!("{}: {err}", vendor.name()));
            println!(
                "{}: {} bytes, sha256 {hash}",
                vendor.name(),
                fs::metadata(path).unwrap().len()
            );
        }
    }

    #[test]
    #[ignore = "requires installer files downloaded from the official endpoints; does not run them"]
    fn verifies_downloaded_epic_and_battlenet_payloads() {
        for (vendor, key) in [
            (Vendor::Epic, "TOOLBOX_EPIC_INSTALLER_TEST"),
            (Vendor::BattleNet, "TOOLBOX_BATTLENET_INSTALLER_TEST"),
        ] {
            let f = fs::File::open(env::var_os(key).expect(key)).unwrap();
            let (path, hash) = stage_installer(f, &AtomicBool::new(false)).unwrap();
            println!(
                "{}: {} bytes, sha256 {hash}",
                vendor.name(),
                fs::metadata(path).unwrap().len()
            );
        }
    }
}
