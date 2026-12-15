//! The official Native AOT Watt Toolkit desktop client, installed without vendor scripts.
use crate::{maintenance, safe_fs};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const URL: &str = "https://github.com/BeyondDimension/SteamTools/releases/download/3.4.0/Steam%2B%2B_v3.4.0_linux_x64_aot.tgz";
const VERSION: &str = "3.4.0";
const BYTES: u64 = 69_606_718;
const SHA: &str = "61db1229b993b87e3627fcee6c688be4b49227a8caab9f2807f407210dec37b5";
const MARKER: &str = ".toolbox-watt-version";
const DIRS: [&str; 3] = ["Icons", "modules", "modules/Accelerator"];
const IGNORE: [&str; 7] = [
    "Steam++.sh",
    "script/online_install.sh",
    "script/uninstall.sh",
    "script/environment_check.sh",
    "script/init_desktop.sh",
    "script/installWattToolkit.desktop",
    "script/offline_init.sh",
];
const FILES: [(&str, u64, &str, bool); 8] = [
    (
        "Steam++",
        107232656,
        "9b334da562924c5a5831349db063cf0d85e5a326c9c79491b5ecf38fa95a6f48",
        true,
    ),
    (
        "libSkiaSharp.so",
        12315528,
        "5614abf99a6b442a38446bf2dcd9ae463332201a7aaba4241a4131abc0d21fa3",
        false,
    ),
    (
        "libHarfBuzzSharp.so",
        3086256,
        "1e31690a3d1c46a5148d2846e1760665a1c649d685c708ab888e3ff5fdc7efa1",
        false,
    ),
    (
        "libe_sqlite3.so",
        1455640,
        "4dc77b4c5c49be108470ada98911a5db7af9be23e923fdc2d00e2b93f55d70ac",
        false,
    ),
    (
        "libe_sqlite3.a",
        1799072,
        "75a5e562fb311c8850d0206239fa0007c7a25579aeaf15a708acc0ad553a60db",
        false,
    ),
    (
        "Icons/Watt-Toolkit.png",
        21312,
        "eef4782ba951b694ba9650aff09f0eed26662c4bd24705324a32b38286dfb402",
        false,
    ),
    (
        "modules/Accelerator/libe_sqlite3.a",
        1799072,
        "75a5e562fb311c8850d0206239fa0007c7a25579aeaf15a708acc0ad553a60db",
        false,
    ),
    (
        "modules/Accelerator/Steam++.Accelerator",
        26800064,
        "558d1b1a90ae14590833aa7b3b7855e0dba44a01ceca8c64be87ba5287de51ba",
        true,
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Install,
    Launch,
    Park,
    Restore,
    DesktopShortcut,
    DesktopRemove,
}

fn invalid() -> io::Error {
    io::Error::other("Unexpected Watt Toolkit file, package checksum, or installation state.")
}

impl Request {
    pub fn parse(action: &str) -> Result<Self, &'static str> {
        match action {
            "watt-install" => Ok(Self::Install),
            "watt-launch" => Ok(Self::Launch),
            "watt-remove" => Ok(Self::Park),
            "watt-restore" => Ok(Self::Restore),
            "watt-desktop-shortcut" => Ok(Self::DesktopShortcut),
            "watt-desktop-remove" => Ok(Self::DesktopRemove),
            _ => Err("Unknown Watt Toolkit action."),
        }
    }

    pub fn describe(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Install, true) => {
                "Install official x86_64 Watt Toolkit 3.4.0 into your private Toolbox directory. Does not start the client, run scripts, or configure proxy or certificates."
            }
            (Self::Install, false) => {
                "校验并安装官方 Watt Toolkit 3.4.0 到私有目录。不启动客户端，不运行安装程序，不改代理或证书。"
            }
            (Self::Launch, true) => {
                "Open the verified official desktop client as the current user. The Toolbox does not enable acceleration, proxy, or certificates."
            }
            (Self::Launch, false) => "打开已校验的官方客户端。工具箱不会修改代理或证书。",
            (Self::Park, true) => {
                "Move only the verified Toolbox Watt installation into a retained backup. Close Watt Toolkit first. Its settings are retained."
            }
            (Self::Park, false) => "退出 Watt Toolkit 后移出工具箱安装，保留备份与设置。",
            (Self::Restore, true) => {
                "Restore the verified private Watt installation without overwriting or automatically launching it."
            }
            (Self::Restore, false) => {
                "恢复经校验的 Watt Toolkit 安装，不覆盖现有目录，不自动启动。"
            }
            (Self::DesktopShortcut, true) => {
                "Verify Watt Toolkit and create a desktop shortcut. Keep this Toolbox executable in place: the shortcut uses it to verify and launch the client. No launch now, no overwrite, proxy or certificate changes."
            }
            (Self::DesktopShortcut, false) => {
                "校验 Watt Toolkit 并创建桌面快捷方式。请保留此工具箱程序的位置，打开快捷方式时会通过工具箱校验并启动客户端。本次不启动、不覆盖、不改代理或证书。"
            }
            (Self::DesktopRemove, true) => {
                "Remove only the matching Watt Toolkit shortcut created by this Toolbox executable. Keep the app, settings and other shortcuts."
            }
            (Self::DesktopRemove, false) => {
                "只移除此工具箱程序创建的 Watt Toolkit 桌面快捷方式。保留应用、设置和其他快捷方式。"
            }
        }
    }

    pub fn execute(self, local: Option<&Path>, flag: &AtomicBool) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 || !cfg!(target_arch = "x86_64") {
            return Err(io::Error::other("Use an ordinary x86_64 desktop account."));
        }
        let home = PathBuf::from(env::var_os("HOME").ok_or_else(invalid)?);
        if !home.is_absolute() || home.canonicalize()? != home {
            return Err(invalid());
        }
        if self == Self::DesktopRemove {
            return crate::shortcuts::watt_desktop(true).map(|path| path.display().to_string());
        }
        if self == Self::DesktopShortcut && inspect() != Status::Active {
            return Err(io::Error::other("Install or restore Watt Toolkit first."));
        }
        let root = root(&home, uid)?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&root)?;
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::other(
                "Another Watt Toolkit operation is active.",
            ));
        }
        let active = root.join("active");
        let parked = root.join("parked");
        match self {
            Self::DesktopShortcut => {
                absent(&parked)?;
                validate(&active, uid)?;
                crate::shortcuts::watt_desktop(false).map(|path| path.display().to_string())
            }
            Self::DesktopRemove => unreachable!("shortcut removal needs no installation"),
            Self::Install => {
                absent(&active)?;
                absent(&parked)?;
                if let Some(path) = local {
                    let data = fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                        .open(path)?;
                    let m = data.metadata()?;
                    if !m.is_file() || m.len() != BYTES {
                        return Err(invalid());
                    }
                    install(&data, &root, uid, flag)?;
                } else {
                    let package = download(&root, flag)?;
                    install(package.as_file(), &root, uid, flag)?;
                }
                Ok(active.display().to_string())
            }
            Self::Park | Self::Restore => {
                require_closed(uid)?;
                let (source, dest) = if self == Self::Park {
                    (&active, &parked)
                } else {
                    (&parked, &active)
                };
                reposition(source, dest, uid)?;
                Ok(dest.display().to_string())
            }
            Self::Launch => {
                if env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none() {
                    return Err(io::Error::other("Watt Toolkit requires a desktop session."));
                }
                require_closed(uid)?;
                validate(&active, uid)?;
                let settings = root.join("profile");
                ensure_dir(&settings, uid, 0o077)?;
                let mut command = Command::new(active.join("Steam++"));
                for (name, folder) in [
                    ("XDG_CONFIG_HOME", "config"),
                    ("XDG_DATA_HOME", "data"),
                    ("XDG_CACHE_HOME", "cache"),
                    ("XDG_STATE_HOME", "state"),
                ] {
                    let path = settings.join(folder);
                    ensure_dir(&path, uid, 0o077)?;
                    command.env(name, path);
                }
                let mut child = command
                    .current_dir(&active)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok("Official Watt Toolkit process started; check its window.".into())
            }
        }
    }
}

#[derive(PartialEq, Eq)]
pub enum Status {
    Missing,
    Active,
    Parked,
    Unknown,
}

/// Read only, no network. Full file validation happens when opening or moving the app.
pub fn inspect() -> Status {
    fn checked() -> io::Result<Status> {
        let uid = unsafe { libc::geteuid() };
        let mut path = PathBuf::from(env::var_os("HOME").ok_or_else(invalid)?);
        if !path.is_absolute() || path.canonicalize()? != path {
            return Err(invalid());
        }
        dir(&path, uid, 0o022)?;
        for name in [".local", "share", "steamos-toolbox", "watt"] {
            path.push(name);
            if absent(&path).is_ok() {
                return Ok(Status::Missing);
            }
            dir(&path, uid, if name == "watt" { 0o077 } else { 0o022 })?;
        }
        let active = path.join("active");
        let parked = path.join("parked");
        if absent(&active).is_ok() && absent(&parked).is_ok() {
            return Ok(Status::Missing);
        }
        let (state, base) = if absent(&active).is_ok() {
            (Status::Parked, parked)
        } else if absent(&parked).is_ok() {
            (Status::Active, active)
        } else {
            return Err(invalid());
        };
        dir(&base, uid, 0o077)?;
        let mut label = String::new();
        read_owned(&base.join(MARKER), VERSION.len() as u64, uid, false)?
            .read_to_string(&mut label)?;
        if label != VERSION {
            return Err(invalid());
        }
        Ok(state)
    }
    checked().unwrap_or(Status::Unknown)
}

fn dir(path: &Path, uid: u32, mask: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & mask != 0 {
        return Err(invalid());
    }
    Ok(())
}

fn ensure_dir(path: &Path, uid: u32, mask: u32) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    dir(path, uid, mask)
}

fn root(home: &Path, uid: u32) -> io::Result<PathBuf> {
    dir(home, uid, 0o022)?;
    let mut current = home.to_path_buf();
    for name in [".local", "share", "steamos-toolbox", "watt"] {
        current.push(name);
        ensure_dir(&current, uid, if name == "watt" { 0o077 } else { 0o022 })?;
    }
    maintenance::reject_mounts(&current, &[])?;
    Ok(current)
}

fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "A Watt installation or backup already exists.",
        )),
    }
}

fn require_closed(uid: u32) -> io::Result<()> {
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        if !entry.metadata().is_ok_and(|m| m.uid() == uid) {
            continue;
        }
        let comm = match fs::read_to_string(entry.path().join("comm")) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if matches!(comm.trim(), "Steam++" | "Steam++.Acceler") {
            return Err(io::Error::other(
                "Close Watt Toolkit and its background process first.",
            ));
        }
    }
    Ok(())
}

fn check_cancel(flag: &AtomicBool) -> io::Result<()> {
    if flag.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Cancelled; no installation was published.",
        ));
    }
    Ok(())
}

fn transfer(
    mut r: impl Read,
    mut w: impl Write,
    cap: u64,
    flag: &AtomicBool,
) -> io::Result<(u64, String)> {
    let mut h = Sha256::new();
    let mut total = 0u64;
    let mut b = [0u8; 65536];
    loop {
        check_cancel(flag)?;
        let n = r.read(&mut b)?;
        if n == 0 {
            break;
        }
        total = total
            .checked_add(n as u64)
            .filter(|n| *n <= cap)
            .ok_or_else(invalid)?;
        h.update(&b[..n]);
        w.write_all(&b[..n])?;
    }
    Ok((total, format!("{:x}", h.finalize())))
}

fn accepts_redirect(url: &str) -> bool {
    url.starts_with("https://release-assets.githubusercontent.com/")
        || url.starts_with("https://objects.githubusercontent.com/")
}

fn download(root: &Path, flag: &AtomicBool) -> io::Result<tempfile::NamedTempFile> {
    check_cancel(flag)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(150)))
        .user_agent("SteamOS-Toolbox")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let mut response = agent.get(URL).call().map_err(io::Error::other)?;
    if response.status().is_redirection() {
        let to = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .filter(|url| accepts_redirect(url))
            .ok_or_else(invalid)?;
        response = agent.get(to).call().map_err(io::Error::other)?;
    }
    if response.status() != 200 {
        return Err(invalid());
    }
    let mut archive = tempfile::NamedTempFile::new_in(root)?;
    let (size, sum) = transfer(response.body_mut().as_reader(), &mut archive, BYTES, flag)?;
    if size != BYTES || sum != SHA {
        return Err(invalid());
    }
    archive.as_file_mut().rewind()?;
    Ok(archive)
}

fn write_new(path: &Path, executable: bool) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if executable { 0o700 } else { 0o600 })
        .open(path)
}

fn read_owned(path: &Path, size: u64, uid: u32, executable: bool) -> io::Result<fs::File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    let mode = if executable { 0o700 } else { 0o600 };
    if !m.is_file()
        || m.uid() != uid
        || m.nlink() != 1
        || m.len() != size
        || m.mode() & 0o7777 != mode
    {
        return Err(invalid());
    }
    Ok(f)
}

fn validate(active: &Path, uid: u32) -> io::Result<()> {
    maintenance::reject_mounts(active, &[])?;
    dir(active, uid, 0o077)?;
    for sub in DIRS {
        dir(&active.join(sub), uid, 0o077)?;
    }
    for parent in ["", "Icons", "modules", "modules/Accelerator"] {
        for entry in fs::read_dir(active.join(parent))? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(active)
                .map_err(io::Error::other)?
                .to_str()
                .ok_or_else(invalid)?;
            if relative != MARKER
                && !DIRS.contains(&relative)
                && !FILES.iter().any(|spec| spec.0 == relative)
            {
                return Err(invalid());
            }
        }
    }
    let mut label = String::new();
    read_owned(&active.join(MARKER), VERSION.len() as u64, uid, false)?
        .read_to_string(&mut label)?;
    if label != VERSION {
        return Err(invalid());
    }
    for (path, size, sha, exec) in FILES {
        let file = read_owned(&active.join(path), size, uid, exec)?;
        let (n, digest) = transfer(file, io::sink(), size, &AtomicBool::new(false))?;
        if n != size || digest != sha {
            return Err(invalid());
        }
    }
    Ok(())
}

fn install(mut package: &fs::File, root: &Path, uid: u32, flag: &AtomicBool) -> io::Result<()> {
    absent(&root.join("active"))?;
    absent(&root.join("parked"))?;
    package.rewind()?;
    let (n, sum) = transfer(&mut package, io::sink(), BYTES, flag)?;
    if n != BYTES || sum != SHA {
        return Err(invalid());
    }
    package.rewind()?;
    let staged = tempfile::Builder::new()
        .prefix(".install-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    for sub in DIRS {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(staged.path().join(sub))?;
    }
    dir(staged.path(), uid, 0o077)?;
    let mut archive = tar::Archive::new(GzDecoder::new(package));
    let mut seen = std::collections::BTreeSet::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        check_cancel(flag)?;
        let path = entry.path()?.to_str().ok_or_else(invalid)?.to_string();
        if !entry.header().entry_type().is_file() || !seen.insert(path.clone()) {
            return Err(invalid());
        }
        if IGNORE.contains(&path.as_str()) {
            continue;
        }
        let &(name, size, hash, exec) = FILES.iter().find(|e| e.0 == path).ok_or_else(invalid)?;
        if entry.size() != size {
            return Err(invalid());
        }
        let destination = staged.path().join(name);
        let mut file = write_new(&destination, exec)?;
        let (len, sum) = transfer(&mut entry, &mut file, size, flag)?;
        if len != size || sum != hash {
            return Err(invalid());
        }
        file.set_permissions(fs::Permissions::from_mode(if exec { 0o700 } else { 0o600 }))?;
        file.sync_all()?;
    }
    if seen.len() != FILES.len() + IGNORE.len() {
        return Err(invalid());
    }
    let mut marker = write_new(&staged.path().join(MARKER), false)?;
    marker.write_all(VERSION.as_bytes())?;
    marker.set_permissions(fs::Permissions::from_mode(0o600))?;
    marker.sync_all()?;
    for p in DIRS.into_iter().rev() {
        fs::File::open(staged.path().join(p))?.sync_all()?;
    }
    fs::File::open(staged.path())?.sync_all()?;
    check_cancel(flag)?;
    safe_fs::rename_new(staged.path(), &root.join("active"))?;
    fs::File::open(root)?.sync_all()?;
    Ok(())
}

fn reposition(from: &Path, to: &Path, uid: u32) -> io::Result<()> {
    absent(to)?;
    validate(from, uid)?;
    safe_fs::rename_new(from, to)?;
    fs::File::open(to.parent().ok_or_else(invalid)?)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_redirect_and_stream_caps_reject_lookalikes_cancellation_and_overruns() {
        assert!(accepts_redirect(
            "https://release-assets.githubusercontent.com/github-production-release-asset/123?test"
        ));
        for bad in [
            "https://evil.example/x",
            "http://release-assets.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com.evil.example/x",
            "https://release-assets.githubusercontent.com@evil.example/x",
        ] {
            assert!(!accepts_redirect(bad));
        }
        assert!(
            transfer(
                b"too big".as_slice(),
                io::sink(),
                3,
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(transfer(b"any".as_slice(), io::sink(), 3, &AtomicBool::new(true)).is_err());
    }

    #[test]
    #[ignore = "requires the pinned official archive via network or TOOLBOX_TEST_WATT_ARCHIVE"]
    fn real_pinned_package_install_park_restore_and_tamper_check() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let uid = unsafe { libc::geteuid() };
        let flag = &AtomicBool::new(false);
        let temporary;
        let provided;
        let package = if let Some(path) = env::var_os("TOOLBOX_TEST_WATT_ARCHIVE") {
            provided = fs::File::open(path).unwrap();
            &provided
        } else {
            temporary = download(root, flag).unwrap();
            temporary.as_file()
        };
        install(package, root, uid, flag).unwrap();
        assert!(install(package, root, uid, flag).is_err());
        let active = root.join("active");
        let parked = root.join("parked");
        assert!(!active.join("Steam++.sh").exists());
        assert!(!active.join("script").exists());
        reposition(&active, &parked, uid).unwrap();
        reposition(&parked, &active, uid).unwrap();
        fs::write(active.join("Icons/Watt-Toolkit.png"), vec![0; 21312]).unwrap();
        assert!(reposition(&active, &parked, uid).is_err());
        assert!(active.is_dir() && !parked.exists());
    }
}
