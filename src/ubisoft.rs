//! Official Ubisoft Connect setup in a separate, reversible user Wine prefix.
use crate::safe_fs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const INSTALLER: &str =
    "https://static3.cdn.ubi.com/orbit/launcher_installer/UbisoftConnectInstaller.exe";
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const RECEIPT: &str = "toolbox-ubisoft.json";
const EXE_PATHS: [&str; 2] = [
    "drive_c/Program Files (x86)/Ubisoft/Ubisoft Game Launcher/UbisoftConnect.exe",
    "drive_c/Program Files/Ubisoft/Ubisoft Game Launcher/UbisoftConnect.exe",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Install,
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

impl Operation {
    pub fn parse(op: &str) -> Result<Self, &'static str> {
        match op {
            "ubisoft-install" => Ok(Self::Install),
            "ubisoft-launch" => Ok(Self::Launch),
            "ubisoft-remove" => Ok(Self::Remove),
            "ubisoft-restore" => Ok(Self::Restore),
            _ => Err("Unknown Ubisoft Connect operation."),
        }
    }

    pub fn describe(self, en: bool) -> String {
        let (zh, english) = match self {
            Self::Install => (
                "从 Ubisoft 官方下载 Windows 安装器，在独立 Wine 前缀运行。需已有可用 Wine 与桌面会话；不会代为登录或安装游戏。",
                "Download the official Windows installer and run it with Wine in a dedicated prefix. Requires working Wine and a desktop session; does not sign in or install games.",
            ),
            Self::Launch => (
                "启动工具箱管理的 Ubisoft Connect，不使用其他 Wine 前缀。",
                "Open the Toolbox-managed Ubisoft Connect in its dedicated prefix.",
            ),
            Self::Remove => (
                "关闭 Wine 后把工具箱管理的前缀移入备份，不删除游戏、存档或任何外部目录。",
                "After closing Wine, park only the Toolbox-managed prefix as a backup. Do not delete games, saves, or external directories.",
            ),
            Self::Restore => (
                "恢复已移出的 Ubisoft Connect 前缀，不覆盖已有安装。",
                "Restore the parked Ubisoft Connect prefix without overwriting an existing installation.",
            ),
        };
        if en { english.into() } else { zh.into() }
    }

    pub fn execute(self, cancel: &AtomicBool) -> io::Result<PathBuf> {
        let paths = Paths::for_user()?;
        match self {
            Self::Install => {
                cancel_check(cancel)?;
                paths.check_new()?;
                wine_ready()?;
                let (installer, sha) = download(cancel)?;
                cancel_check(cancel)?;
                paths.install(&sha, installer.as_ref(), |prefix, file| {
                    let child = wine_command(prefix, file).spawn()?;
                    finish(child, cancel, Duration::from_secs(1200))
                })
            }
            Self::Launch => {
                let exe = paths.launch_path()?;
                wine_ready()?;
                let mut child = wine_command(&paths.active.join("pfx"), &exe).spawn()?;
                let end = Instant::now() + Duration::from_millis(600);
                loop {
                    match child.try_wait()? {
                        Some(rc) if rc.success() => return Ok(exe),
                        Some(rc) => {
                            return Err(io::Error::other(format!(
                                "Ubisoft Connect exited with {rc}."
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
            Self::Remove | Self::Restore => {
                require_wine_idle()?;
                if self == Self::Remove {
                    paths.park()
                } else {
                    paths.restore()
                }
            }
        }
    }
}

pub fn inspect() -> io::Result<Installed> {
    Paths::for_user()?.status()
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    vendor: String,
    source: String,
    sha256: String,
}

struct Paths {
    home: PathBuf,
    base: PathBuf,
    active: PathBuf,
    parked: PathBuf,
    uid: u32,
}
impl Paths {
    fn for_user() -> io::Result<Self> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other("Run the Toolbox as a regular user."));
        }
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("Absolute HOME required."))?
            .canonicalize()?;
        Ok(Self::new(home, uid))
    }
    fn new(home: PathBuf, uid: u32) -> Self {
        let base = home.join(".local/share/steamos-toolbox/launchers");
        Self {
            home,
            active: base.join("ubisoft-connect"),
            parked: base.join("ubisoft-connect-backup"),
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
        if exists(&self.active)? || exists(&self.parked)? {
            return Err(io::Error::other(
                "An installation or backup already exists; nothing will be overwritten.",
            ));
        }
        Ok(())
    }
    fn receipt(&self, p: &Path) -> io::Result<()> {
        checked_dir(p, self.uid)?;
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(p.join(RECEIPT))?;
        if !f.metadata()?.is_file() {
            return Err(io::Error::other("Missing regular launcher receipt."));
        }
        let mut b = Vec::new();
        f.take(4097).read_to_end(&mut b)?;
        if b.len() > 4096 {
            return Err(io::Error::other("Invalid launcher receipt."));
        }
        let r: Receipt = serde_json::from_slice(&b).map_err(io::Error::other)?;
        if r.vendor != "ubisoft-connect"
            || r.source != INSTALLER
            || r.sha256.len() != 64
            || !r.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(io::Error::other(
                "Not a Toolbox-managed Ubisoft Connect installation.",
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
            vendor: "ubisoft-connect".into(),
            source: INSTALLER.into(),
            sha256: digest.into(),
        };
        let setup = (|| {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(self.active.join(RECEIPT))?;
            serde_json::to_writer(&mut f, &receipt).map_err(io::Error::other)?;
            f.sync_all()?;
            fs::DirBuilder::new().mode(0o700).create(&prefix)?;
            Ok::<(), io::Error>(())
        })();
        if let Err(error) = setup {
            let _ = fs::remove_file(self.active.join(RECEIPT));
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
    fn discover(&self, root: &Path) -> io::Result<PathBuf> {
        let prefix = root.join("pfx");
        checked_dir(&prefix, self.uid)?;
        for rel in EXE_PATHS {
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
            "UbisoftConnect.exe was not found in the managed prefix.",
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

fn download(cancel: &AtomicBool) -> io::Result<(tempfile::TempPath, String)> {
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
    let mut response = agent.get(INSTALLER).call().map_err(io::Error::other)?;
    let mut reader = response.body_mut().as_reader();
    let mut file = tempfile::Builder::new()
        .prefix("toolbox-ubisoft-")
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
                "Ubisoft installer exceeded the download limit.",
            ));
        }
        file.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
    file.flush()?;
    file.as_file_mut().seek(SeekFrom::Start(0))?;
    if !is_pe(file.as_file_mut())? {
        return Err(io::Error::other(
            "Ubisoft did not return a valid Windows installer.",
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
        let name = match fs::read_to_string(e.path().join("comm")) {
            Ok(n) => n.to_ascii_lowercase(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let name = name.trim();
        if matches!(
            name,
            "wine" | "wine64" | "wine-preloader" | "wine64-preloader" | "wineserver"
        ) || name.starts_with("ubisoftconnect")
        {
            return Err(io::Error::other(
                "Close Ubisoft Connect and active Wine processes before moving its prefix.",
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
        let paths = Paths::new(home.path().to_owned(), unsafe { libc::geteuid() });
        let data = pe_fixture();
        let testfile = home.path().join("fixture.exe");
        let digest = format!("{:x}", Sha256::digest(&data));
        fs::write(&testfile, &data).unwrap();
        let exe = paths
            .install(&digest, &testfile, |p, f| {
                assert_eq!(f, testfile);
                let exe = p.join(EXE_PATHS[0]);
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
        let paths = Paths::new(home.path().to_owned(), unsafe { libc::geteuid() });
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
        let exe = paths.active.join("pfx").join(EXE_PATHS[0]);
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&file, &exe).unwrap();
        assert!(paths.launch_path().is_err());
        assert_eq!(fs::read(&file).unwrap(), data);
    }
}
