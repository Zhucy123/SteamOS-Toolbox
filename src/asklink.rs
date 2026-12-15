//! User-owned AskLink files and desktop launcher. Installation never launches the app.
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const URL: &str = "https://dl.asklink.com/download/linux/AskLink-4.4.2.6-x86_64.deb";
// Fixed integrity anchor measured from the publisher's HTTPS distribution,
// not a publisher signature or a trust claim covering other versions.
const DIGEST: &str = "f9988b5b0ac871b533bf551f4bc9b9278964d79576348d748aba1714c73497e3";
const LENGTH: usize = 40_402_390;
const PREFIX: &str = "opt/AskLink/";
const FILES: [(&str, u64); 5] = [
    ("opt/AskLink/AskLink", 52_276_800),
    (
        "opt/AskLink/SkinSources/Fonts/SC/Noto_Sans_SC.pack",
        13_075_653,
    ),
    ("opt/AskLink/SkinSources/Skin/Skin", 6_562_737),
    ("usr/share/applications/AskLink.desktop", 181),
    ("usr/share/icons/hicolor/scalable/apps/AskLink.svg", 909),
];

pub fn plan(en: bool) -> &'static str {
    if en {
        "Stage the pinned AskLink 4.4.2.6 x86-64 files from the publisher in a new private user directory. No package manager, administrator access, launch, autostart, or remote connection. Runtime compatibility has not been verified."
    } else {
        "从厂商下载固定版 AskLink 4.4.2.6 x86_64 文件，并暂存到新的当前用户私有目录。不使用包管理器、提权、启动、自启或远程连接。运行兼容性尚未验证。"
    }
}

pub fn setup_plan(local: Option<&Path>, en: bool) -> String {
    let package = match (local, en) {
        (Some(path), true) => format!("Use the local package offline: {}", path.display()),
        (Some(path), false) => format!("离线使用本地安装包：{}", path.display()),
        (None, true) => format!("Download from the publisher: {URL}"),
        (None, false) => format!("从厂商下载：{URL}"),
    };
    let detail = if en {
        "Verify the pinned SHA-256 and install AskLink 4.4.2.6 x86_64 files and a menu entry for this user. No administrator access, service, autostart, launch or remote connection. SteamOS runtime compatibility is unverified."
    } else {
        "核对固定 SHA-256，为当前用户安装 AskLink 4.4.2.6 x86_64 程序和应用菜单入口。不提权、不设置服务或自启、不启动或远程连接。SteamOS 运行兼容性尚未验证。"
    };
    format!("{detail}\n{package}")
}

const PARTS: [&str; 3] = [".local", "share", "steamos-toolbox"];
const STAGED: &str = "asklink-4.4.2.6";
const PARKED: &str = ".asklink-4.4.2.6-parked";

fn user() -> io::Result<(PathBuf, u32)> {
    let uid = unsafe { libc::geteuid() };
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| bad("Missing HOME."))?;
    if uid == 0 || !home.is_absolute() || home.canonicalize()? != home {
        return Err(bad("Use a regular desktop user with a canonical HOME."));
    }
    checked_dir(&home, uid)?;
    Ok((home, uid))
}

// Walk each component relative to an already opened directory. Keep the
// parent descriptor alive across verification, publication and rename.
fn pinned(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

fn directory(path: &Path, uid: u32, private: bool) -> io::Result<File> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let m = dir.metadata()?;
    if m.uid() != uid || m.mode() & 0o022 != 0 || (private && m.mode() & 0o7777 != 0o700) {
        return Err(bad("Unsafe AskLink directory ownership or permissions."));
    }
    Ok(dir)
}

fn store(home: &Path, uid: u32, create: bool) -> io::Result<File> {
    let mut parent = directory(home, uid, false)?;
    for part in PARTS {
        let path = pinned(&parent).join(part);
        if create {
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        parent = directory(&path, uid, false)?;
    }
    Ok(parent)
}

fn lock(root: &File) -> io::Result<()> {
    if unsafe { libc::flock(root.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Empty,
    Staged,
    Installed,
    Parked,
    Unavailable,
}

fn state(root: &File, uid: u32) -> io::Result<State> {
    let exists = |name: &str| match directory(&pinned(root).join(name), uid, true) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    };
    Ok(match (exists(STAGED)?, exists(PARKED)?) {
        (true, false) => State::Staged,
        (false, true) => State::Parked,
        (false, false) => State::Empty,
        _ => State::Unavailable,
    })
}

// A presence hint only. Never claim that a non-empty tree has been verified.
const ENTRY: &str = "org.steamos_toolbox.AskLink.desktop";

fn menu_text(home: &Path) -> io::Result<String> {
    let dir = home.join(PARTS.join("/")).join(STAGED);
    let exe = dir.join("AskLink");
    let exe = crate::shortcuts::safe_exec_path(&exe)?;
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=AskLink (SteamOS Toolbox)\nExec=\"{exe}\"\nPath={}\nTerminal=false\nCategories=Network;RemoteAccess;\n",
        dir.display()
    ))
}

fn applications(home: &Path, uid: u32, create: bool) -> io::Result<File> {
    let mut current = directory(home, uid, false)?;
    for component in [".local", "share", "applications"] {
        let path = pinned(&current).join(component);
        if create && component == "applications" {
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        current = directory(&path, uid, false)?;
    }
    Ok(current)
}

fn check_entry(apps: &File, home: &Path, uid: u32) -> io::Result<()> {
    let entry = menu_text(home)?;
    check_file(
        apps,
        uid,
        ENTRY,
        0o600,
        entry.len() as u64,
        &format!("{:x}", Sha256::digest(entry)),
    )
}

fn managed_state(home: &Path, uid: u32, files: State) -> io::Result<State> {
    let apps = match applications(home, uid, false) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(files),
        Err(e) => return Err(e),
    };
    match fs::symlink_metadata(pinned(&apps).join(ENTRY)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(files),
        Err(e) => Err(e),
        Ok(_) if files == State::Staged => {
            check_entry(&apps, home, uid)?;
            Ok(State::Installed)
        }
        Ok(_) => Ok(State::Unavailable),
    }
}

fn menu_preflight(home: &Path) -> io::Result<String> {
    let data = home.join(".local/share");
    if env::var_os("XDG_DATA_HOME").is_some_and(|dir| !dir.is_empty() && Path::new(&dir) != data) {
        return Err(bad(
            "AskLink menu installation requires the default XDG data directory.",
        ));
    }
    menu_text(home)
}

fn install_menu(home: &Path, uid: u32) -> io::Result<String> {
    let entry = menu_preflight(home)?;
    let apps = applications(home, uid, true)?;
    let mut stage = tempfile::NamedTempFile::new_in(pinned(&apps))?;
    stage.write_all(entry.as_bytes())?;
    stage.as_file().sync_all()?;
    stage
        .persist_noclobber(pinned(&apps).join(ENTRY))
        .map_err(|e| e.error)?;
    apps.sync_all()?;
    check_entry(&apps, home, uid)?;
    Ok(home
        .join(".local/share/applications")
        .join(ENTRY)
        .display()
        .to_string())
}

fn remove_menu(home: &Path, uid: u32) -> io::Result<String> {
    let apps = applications(home, uid, false)?;
    check_entry(&apps, home, uid)?;
    fs::remove_file(pinned(&apps).join(ENTRY))?;
    apps.sync_all()?;
    Ok("AskLink menu entry removed. Verified files retained for reinstall or deletion.".into())
}

fn same_object(path: &Path, identity: &fs::Metadata) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if m.file_type() != identity.file_type()
        || (m.dev(), m.ino()) != (identity.dev(), identity.ino())
    {
        return Err(bad(
            "AskLink files changed concurrently. Inspect both paths.",
        ));
    }
    Ok(())
}

// Do not signal processes or inspect their arguments. A launcher can use a
// descriptor path, so match the executable inode, not just its process name.
fn require_stopped(procfs: &Path, uid: u32, program: &fs::Metadata) -> io::Result<()> {
    let gone = |e: &io::Error| {
        e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
    };
    for entry in fs::read_dir(procfs)? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        let pid = entry.path();
        match fs::symlink_metadata(&pid) {
            Ok(m) if m.uid() == uid && m.is_dir() => (),
            Ok(_) => continue,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e),
        }
        let active = match fs::metadata(pid.join("exe")) {
            Ok(m) => (m.dev(), m.ino()) == (program.dev(), program.ino()),
            Err(e) if gone(&e) => continue,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                match fs::read_to_string(pid.join("comm")) {
                    Ok(name) => name.trim().eq_ignore_ascii_case("AskLink"),
                    Err(e) if gone(&e) => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        if active {
            return Err(bad(
                "Quit AskLink before moving or removing the application.",
            ));
        }
    }
    Ok(())
}

// Install, reversible uninstall and offline reinstall all use the same two
// no-replace renames. The private directory holds only our menu file, never
// user settings. Roll back both names on a conflict, without overwriting
// anything that appeared during the operation.
fn switch_install(
    home: &Path,
    uid: u32,
    root: &File,
    source: &Path,
    id: &fs::Metadata,
    installing: bool,
) -> io::Result<String> {
    let text = menu_text(home)?;
    let apps = applications(home, uid, installing)?;
    let scratch = tempfile::Builder::new()
        .prefix(".asklink-menu-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(pinned(root))?;
    let private = directory(scratch.path(), uid, true)?;
    if installing {
        let mut menu = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(pinned(&private).join(ENTRY))?;
        menu.write_all(text.as_bytes())?;
        menu.sync_all()?;
    }
    let (old, new, name, expected) = if installing {
        (&private, &apps, STAGED, State::Installed)
    } else {
        (&apps, &private, PARKED, State::Parked)
    };
    let before = pinned(old).join(ENTRY);
    let after = pinned(new).join(ENTRY);
    let menu_id = fs::symlink_metadata(&before)?;
    check_entry(old, home, uid)?;
    let dest = pinned(root).join(name);
    same_object(source, id)?;
    // Never recursively remove the scratch directory after a live menu has
    // been moved into it. A failed rollback must leave that file recoverable.
    let scratch_path = scratch.keep();
    let mut moved_app = false;
    let mut moved_menu = false;
    let result = (|| -> io::Result<()> {
        crate::safe_fs::rename_new(source, &dest)?;
        moved_app = true;
        root.sync_all()?;
        same_object(&dest, id)?;
        same_object(&before, &menu_id)?;
        crate::safe_fs::rename_new(&before, &after)?;
        moved_menu = true;
        apps.sync_all()?;
        private.sync_all()?;
        verify_tree(&directory(&dest, uid, true)?, uid)?;
        same_object(&home.join(PARTS.join("/")).join(name), id)?;
        same_object(&after, &menu_id)?;
        check_entry(new, home, uid)?;
        if managed_state(home, uid, state(root, uid)?)? != expected {
            return Err(bad("Could not verify the resulting AskLink installation."));
        }
        if !installing {
            fs::remove_file(&after)?;
        }
        Ok(())
    })();
    if let Err(failure) = result {
        let rollback = (|| -> io::Result<()> {
            if moved_menu {
                same_object(&after, &menu_id)?;
                check_entry(new, home, uid)?;
                crate::safe_fs::rename_new(&after, &before)?;
                apps.sync_all()?;
            }
            if moved_app {
                same_object(&dest, id)?;
                crate::safe_fs::rename_new(&dest, source)?;
                root.sync_all()?;
            }
            if installing {
                same_object(&before, &menu_id)?;
                check_entry(old, home, uid)?;
                fs::remove_file(&before)?;
            }
            fs::remove_dir(&scratch_path)
        })();
        if let Err(problem) = rollback {
            return Err(io::Error::other(format!(
                "{failure}. AskLink rollback incomplete: {problem}. Check {:?} under ~/.local/share/steamos-toolbox.",
                scratch_path.file_name().unwrap()
            )));
        }
        return Err(failure);
    }
    fs::remove_dir(scratch_path)?;
    root.sync_all()?;
    Ok(if installing {
        format!(
            "AskLink 4.4.2.6 installed. SHA-256 OK. Menu: {}",
            home.join(".local/share/applications").join(ENTRY).display()
        )
    } else {
        "AskLink menu removed and program parked. Settings kept. Undo with asklink-reinstall."
            .into()
    })
}

// Never recursively delete unknown contents. Detach the checked tree into a
// private directory and verify it again before removing only named files.
fn purge(root: &File, source: &Path, uid: u32, identity: &fs::Metadata) -> io::Result<String> {
    let trash = tempfile::Builder::new()
        .prefix(".asklink-cleanup-")
        .tempdir_in(pinned(root))?
        .keep();
    let path = trash.join("payload");
    if let Err(e) = crate::safe_fs::rename_new(source, &path) {
        let _ = fs::remove_dir(&trash);
        return Err(e);
    }
    let cleanup = || -> io::Result<()> {
        let dir = directory(&path, uid, true)?;
        let current = dir.metadata()?;
        if (current.dev(), current.ino()) != (identity.dev(), identity.ino()) {
            return Err(bad("The AskLink directory changed."));
        }
        verify_tree(&dir, uid)?;
        let skin = directory(&pinned(&dir).join("SkinSources"), uid, true)?;
        let themes = directory(&pinned(&skin).join("Skin"), uid, true)?;
        let fonts = directory(&pinned(&skin).join("Fonts"), uid, true)?;
        let sc = directory(&pinned(&fonts).join("SC"), uid, true)?;
        for (folder, name) in [
            (&dir, "AskLink"),
            (&themes, "Skin"),
            (&sc, "Noto_Sans_SC.pack"),
            (&dir, "SOURCE.txt"),
        ] {
            fs::remove_file(pinned(folder).join(name))?;
        }
        for (folder, name) in [
            (&fonts, "SC"),
            (&skin, "Fonts"),
            (&skin, "Skin"),
            (&dir, "SkinSources"),
        ] {
            fs::remove_dir(pinned(folder).join(name))?;
        }
        fs::remove_dir(&path)?;
        fs::remove_dir(&trash)?;
        root.sync_all()
    };
    cleanup().map_err(|e|io::Error::other(format!("Check the retained AskLink cleanup folder {:?} under ~/.local/share/steamos-toolbox: {e}",trash.file_name().unwrap())))?;
    Ok(
        "Removed verified AskLink application files. Settings and other installations were kept."
            .into(),
    )
}

pub fn availability() -> State {
    let Ok((home, uid)) = user() else {
        return State::Unavailable;
    };
    let files = match store(&home, uid, false) {
        Ok(root) => state(&root, uid).unwrap_or(State::Unavailable),
        Err(e) if e.kind() == io::ErrorKind::NotFound => State::Empty,
        Err(_) => State::Unavailable,
    };
    managed_state(&home, uid, files).unwrap_or(State::Unavailable)
}

pub fn stage(local: Option<&Path>) -> io::Result<String> {
    stage_cancellable(local, &AtomicBool::new(false))
}

pub fn stage_cancellable(local: Option<&Path>, cancel: &AtomicBool) -> io::Result<String> {
    deploy(local, false, cancel)
}

pub fn setup(local: Option<&Path>, cancel: &AtomicBool) -> io::Result<String> {
    deploy(local, true, cancel)
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(bad("AskLink installation cancelled before publication."));
    }
    Ok(())
}

fn read_package(reader: impl Read, cancel: &AtomicBool) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(LENGTH);
    let mut source = reader.take(LENGTH as u64 + 1);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = source.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    if bytes.len() != LENGTH || format!("{:x}", Sha256::digest(&bytes)) != DIGEST {
        return Err(bad(
            "The package does not match the pinned AskLink release.",
        ));
    }
    Ok(bytes)
}

fn deploy(local: Option<&Path>, install: bool, cancel: &AtomicBool) -> io::Result<String> {
    check_cancel(cancel)?;
    let (home, uid) = user()?;
    if availability() != State::Empty {
        return Err(bad(
            "Check the existing AskLink stage or restore the parked copy first.",
        ));
    }
    if install {
        menu_preflight(&home)?;
    }
    let bytes = if let Some(path) = local {
        if !path.is_absolute() {
            return Err(bad(
                "Choose the absolute path to the pinned AskLink package.",
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != LENGTH as u64 {
            return Err(bad("Choose the exact regular AskLink 4.4.2.6 package."));
        }
        read_package(file, cancel)?
    } else {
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
        if response.status() != 200 {
            return Err(bad("The publisher did not return the expected package."));
        }
        read_package(response.body_mut().as_reader(), cancel)?
    };
    let data = data_tar(&bytes)?;
    check_cancel(cancel)?;
    // Do not create user directories when the upstream package fails validation.
    let root = store(&home, uid, true)?;
    lock(&root)?;
    if managed_state(&home, uid, state(&root, uid)?)? != State::Empty {
        return Err(bad(
            "AskLink changed during the download. Refresh and retry.",
        ));
    }
    let temp = unpack(&pinned(&root), data)?;
    check_cancel(cancel)?;
    if install {
        let id = directory(temp.path(), uid, true)?.metadata()?;
        // After publication nobody may recursively clean a path that another
        // application could recreate. Only clean our verified private tree.
        let source = temp.keep();
        let result = switch_install(&home, uid, &root, &source, &id, true);
        if let Err(error) = &result
            && source.try_exists()?
        {
            same_object(&source, &id)?;
            purge(&root, &source, uid, &id).map_err(|cleanup| {
                io::Error::other(format!("{error}. AskLink cleanup: {cleanup}"))
            })?;
        }
        return result;
    }
    publish(temp, &pinned(&root), STAGED)?;
    Ok(home
        .join(PARTS.join("/"))
        .join(STAGED)
        .display()
        .to_string())
}

fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "AskLink staging destination already exists.",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn bad(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn checked_dir(path: &Path, uid: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
        return Err(bad(
            "The data path must use owned, non-symlink directories.",
        ));
    }
    Ok(())
}

fn data_tar(mut bytes: &[u8]) -> io::Result<&[u8]> {
    bytes = bytes
        .strip_prefix(b"!<arch>\n")
        .ok_or_else(|| bad("Invalid package header."))?;
    let mut data = None;
    for expected in ["debian-binary", "control.tar.gz", "data.tar.gz"] {
        let (header, rest) = bytes
            .split_at_checked(60)
            .ok_or_else(|| bad("Truncated package."))?;
        let name = std::str::from_utf8(&header[..16])
            .map_err(io::Error::other)?
            .trim_end();
        if name.trim_end_matches('/') != expected || &header[58..] != b"`\n" {
            return Err(bad("Unexpected package members."));
        }
        let size: usize = std::str::from_utf8(&header[48..58])
            .map_err(io::Error::other)?
            .trim()
            .parse()
            .map_err(io::Error::other)?;
        let (payload, rest) = rest
            .split_at_checked(size)
            .ok_or_else(|| bad("Truncated member."))?;
        bytes = if size % 2 == 1 {
            rest.strip_prefix(b"\n")
                .ok_or_else(|| bad("Invalid member alignment."))?
        } else {
            rest
        };
        match expected {
            "debian-binary" if payload != b"2.0\n" => return Err(bad("Unsupported DEB package.")),
            "data.tar.gz" => data = Some(payload),
            _ => (),
        }
    }
    if !bytes.is_empty() {
        return Err(bad("Unexpected extra package data."));
    }
    data.ok_or_else(|| bad("Missing DEB data archive."))
}

fn unpack(root: &Path, data: &[u8]) -> io::Result<tempfile::TempDir> {
    let temp = tempfile::Builder::new()
        .prefix(".asklink-stage-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let mut seen = [false; FILES.len()];
    let mut tar = tar::Archive::new(GzDecoder::new(data).take(74 * 1024 * 1024));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let raw = entry.path_bytes();
        let path = std::str::from_utf8(&raw).map_err(io::Error::other)?;
        let path = path.strip_prefix("./").unwrap_or(path);
        if entry.header().entry_type().is_dir() {
            if entry.size() != 0
                || !(path.is_empty()
                    || path == "."
                    || FILES.iter().any(|(file, _)| {
                        file.strip_prefix(path.trim_end_matches('/'))
                            .is_some_and(|tail| tail.starts_with('/'))
                    }))
            {
                return Err(bad("Unexpected bundled directory."));
            }
            continue;
        }
        let idx = FILES
            .iter()
            .position(|(item, _)| path == *item)
            .ok_or_else(|| bad("Unexpected bundled file."))?;
        if !entry.header().entry_type().is_file() || entry.size() != FILES[idx].1 || seen[idx] {
            return Err(bad("Unexpected bundled file shape."));
        }
        seen[idx] = true;
        if let Some(local) = FILES[idx].0.strip_prefix(PREFIX) {
            let target = temp.path().join(local);
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(target.parent().ok_or_else(|| bad("Invalid file parent."))?)?;
            let mut dst = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(if idx == 0 { 0o700 } else { 0o600 })
                .open(target)?;
            if io::copy(&mut entry, &mut dst)? != FILES[idx].1 {
                return Err(bad("Truncated staged file."));
            }
            dst.sync_all()?;
        }
    }
    if !seen.into_iter().all(|s| s) {
        return Err(bad("The required AskLink payload is incomplete."));
    }
    let mut receipt = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp.path().join("SOURCE.txt"))?;
    writeln!(
        receipt,
        "{URL}\nSHA-256 {DIGEST}\nStaged only. No shortcut, service, or autostart enrolled."
    )?;
    receipt.sync_all()?;
    for dir in [
        "SkinSources/Fonts/SC",
        "SkinSources/Fonts",
        "SkinSources/Skin",
        "SkinSources",
        "",
    ] {
        File::open(temp.path().join(dir))?.sync_all()?;
    }
    let uid = unsafe { libc::geteuid() };
    verify_tree(&directory(temp.path(), uid, true)?, uid)?;
    Ok(temp)
}

fn publish(temp: tempfile::TempDir, root: &Path, name: &str) -> io::Result<PathBuf> {
    let dest = root.join(name);
    absent(&dest)?;
    crate::safe_fs::rename_new(temp.path(), &dest)?;
    let _ = temp.keep();
    File::open(root)?.sync_all()?;
    Ok(dest)
}

// SHA-256 of the three files in the DEB pinned above. Never take the
// expected hashes from a writable receipt next to the staged executable.
const PAYLOAD: [&str; 3] = [
    "457c6e074429acae039f720591144b583b11d823061f43e9aeb67c1138058ee4",
    "e1607a81f44bce6846d78d240b8d85ead1563a90c25609c1a5542dfb96ef7fee",
    "be435be749dfab89605777f8dcec09a320ce20cdc2acc96d41959cea1f707259",
];

fn exact(dir: &File, names: &[&str]) -> io::Result<()> {
    let mut count = 0;
    for entry in fs::read_dir(pinned(dir))? {
        let name = entry?.file_name();
        if !names.iter().any(|expected| name == *expected) {
            return Err(bad("Unexpected item in the AskLink stage."));
        }
        count += 1;
    }
    if count != names.len() {
        return Err(bad("Incomplete AskLink stage."));
    }
    Ok(())
}

fn check_file(
    dir: &File,
    uid: u32,
    name: &str,
    mode: u32,
    length: u64,
    hash: &str,
) -> io::Result<()> {
    let path = pinned(dir).join(name);
    let valid = |m: &fs::Metadata| {
        m.is_file()
            && m.nlink() == 1
            && m.uid() == uid
            && m.mode() & 0o7777 == mode
            && m.len() == length
    };
    let before = fs::symlink_metadata(&path)?;
    if !valid(&before) {
        return Err(bad("Invalid AskLink file, size, link or permissions."));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(&path)?;
    let m = file.metadata()?;
    let mut digest = Sha256::new();
    if !valid(&m)
        || m.ino() != before.ino()
        || m.dev() != before.dev()
        || io::copy(&mut file.take(length + 1), &mut digest)? != length
        || format!("{:x}", digest.finalize()) != hash
    {
        return Err(bad("AskLink file verification failed."));
    }
    Ok(())
}

fn verify_tree(dir: &File, uid: u32) -> io::Result<()> {
    exact(dir, &["AskLink", "SOURCE.txt", "SkinSources"])?;
    let receipt = format!(
        "{URL}\nSHA-256 {DIGEST}\nStaged only. No shortcut, service, or autostart enrolled.\n"
    );
    check_file(
        dir,
        uid,
        "SOURCE.txt",
        0o600,
        receipt.len() as u64,
        &format!("{:x}", Sha256::digest(receipt)),
    )?;
    let child = |dir: &File, name: &str| directory(&pinned(dir).join(name), uid, true);
    let resources = child(dir, "SkinSources")?;
    exact(&resources, &["Fonts", "Skin"])?;
    let fonts = child(&resources, "Fonts")?;
    exact(&fonts, &["SC"])?;
    let chinese = child(&fonts, "SC")?;
    exact(&chinese, &["Noto_Sans_SC.pack"])?;
    let skin = child(&resources, "Skin")?;
    exact(&skin, &["Skin"])?;
    check_file(dir, uid, "AskLink", 0o700, FILES[0].1, PAYLOAD[0])?;
    check_file(
        &chinese,
        uid,
        "Noto_Sans_SC.pack",
        0o600,
        FILES[1].1,
        PAYLOAD[1],
    )?;
    check_file(&skin, uid, "Skin", 0o600, FILES[2].1, PAYLOAD[2])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Verify,
    Park,
    Restore,
    Install,
    Uninstall,
    Reinstall,
    Launch,
    Remove,
    Purge,
}

impl Request {
    pub fn plan(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Install, true) => {
                "Verify staged AskLink and install an application menu entry for this user. No launch or autostart."
            }
            (Self::Install, false) => {
                "校验暂存的 AskLink 并安装到当前用户应用菜单。不启动，不设置自启。"
            }
            (Self::Uninstall, true) => {
                "Quit AskLink first. Remove the verified menu entry and move the installed app aside. Keeps all files, settings and disk usage. Reinstall offline to undo."
            }
            (Self::Uninstall, false) => {
                "请先退出 AskLink。校验后移除应用菜单入口并移出程序。保留全部文件和设置，不释放空间，可离线恢复安装。"
            }
            (Self::Reinstall, true) => {
                "Reinstall the parked AskLink files and menu entry offline after SHA-256 verification. No overwrite, launch, autostart or connection."
            }
            (Self::Reinstall, false) => {
                "离线核对 SHA-256，恢复已移出的 AskLink 程序和应用菜单入口。不覆盖、不启动、不自启、不连接。"
            }
            (Self::Launch, true) => {
                "Verify and open this user’s installed AskLink. No target is passed. Review sharing and access settings in the client."
            }
            (Self::Launch, false) => {
                "校验并打开已安装的 AskLink。不传入连接目标。请在客户端核对共享和访问设置。"
            }
            (Self::Remove, true) => {
                "Close AskLink first. Remove only the managed application menu entry. Keep the staged files and user settings."
            }
            (Self::Remove, false) => {
                "请先退出 AskLink。卸载工具箱创建的应用菜单入口，保留暂存文件和用户设置。"
            }
            (Self::Purge, true) => {
                "Close AskLink first. Permanently delete the verified staged or parked app files. This cannot be undone. Keep personal settings and other installations."
            }
            (Self::Purge, false) => {
                "请先退出 AskLink。永久删除核验过的暂存或已移出程序文件，无法撤销。保留个人设置和其他安装。"
            }
            (Self::Verify, true) => {
                "Check the staged or parked AskLink 4.4.2.6 files against the pinned SHA-256 values offline. No launch or changes."
            }
            (Self::Verify, false) => {
                "离线复核暂存或已移出的 AskLink 4.4.2.6 文件和固定 SHA-256。不启动，不修改。"
            }
            (Self::Park, true) => {
                "Close AskLink first. Verify and move the staged 4.4.2.6 directory aside. No deletion, launch or change to settings."
            }
            (Self::Park, false) => {
                "请先退出 AskLink。离线校验并移出暂存的 4.4.2.6 目录，可恢复。不删除、不启动、不改设置。"
            }
            (Self::Restore, true) => {
                "Verify and restore the parked AskLink 4.4.2.6 stage without overwriting, launching or changing settings."
            }
            (Self::Restore, false) => {
                "离线校验后恢复已移出的 AskLink 4.4.2.6 暂存目录。不覆盖、不启动、不改设置。"
            }
        }
    }

    pub fn execute(self) -> io::Result<String> {
        let (home, uid) = user()?;
        let root = store(&home, uid, false)?;
        lock(&root)?;
        let (from, to) = match (managed_state(&home, uid, state(&root, uid)?)?, self) {
            (State::Installed, Self::Verify | Self::Launch | Self::Remove | Self::Uninstall)
            | (State::Staged, Self::Install | Self::Purge) => (STAGED, PARKED),
            (State::Parked, Self::Purge) => (PARKED, STAGED),
            (State::Staged, Self::Verify | Self::Park) => (STAGED, PARKED),
            (State::Parked, Self::Verify | Self::Restore | Self::Reinstall) => (PARKED, STAGED),
            _ => return Err(bad("Missing or conflicting AskLink stage. Nothing moved.")),
        };
        let source = pinned(&root).join(from);
        let dest = pinned(&root).join(to);
        let dir = directory(&source, uid, true)?;
        let id = dir.metadata()?;
        verify_tree(&dir, uid)?;
        if matches!(
            self,
            Self::Uninstall | Self::Reinstall | Self::Remove | Self::Park | Self::Purge
        ) {
            require_stopped(
                Path::new("/proc"),
                uid,
                &fs::symlink_metadata(pinned(&dir).join("AskLink"))?,
            )?;
        }
        same_object(&source, &id)?;
        match self {
            Self::Install => return install_menu(&home, uid),
            Self::Uninstall | Self::Reinstall => {
                menu_preflight(&home)?;
                return switch_install(&home, uid, &root, &source, &id, self == Self::Reinstall);
            }
            Self::Remove => return remove_menu(&home, uid),
            Self::Purge => return purge(&root, &source, uid, &id),
            Self::Launch => {
                if !["DISPLAY", "WAYLAND_DISPLAY"]
                    .iter()
                    .any(|var| env::var_os(var).is_some_and(|value| !value.is_empty()))
                {
                    return Err(bad("Open a desktop session to launch AskLink."));
                }
                let file = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(pinned(&dir).join("AskLink"))?;
                let mut digest = Sha256::new();
                if io::copy(&mut (&file).take(FILES[0].1 + 1), &mut digest)? != FILES[0].1
                    || format!("{:x}", digest.finalize()) != PAYLOAD[0]
                {
                    return Err(bad("AskLink changed before launch."));
                }
                let mut command = std::process::Command::new(pinned(&file));
                command.current_dir(pinned(&dir));
                crate::gaming::dispatch_command(command, "AskLink").map_err(io::Error::other)?;
                return Ok("AskLink launch requested. No connection was requested.".into());
            }
            _ => (),
        }
        let result = if self == Self::Verify {
            from
        } else {
            crate::safe_fs::rename_new(&source, &dest)?;
            root.sync_all()?;
            same_object(&dest, &id)?;
            to
        };
        Ok(format!(
            "SHA-256 OK · {}",
            home.join(PARTS.join("/")).join(result).display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_download_and_active_executable_are_refused_without_signals() {
        let cancelled = AtomicBool::new(true);
        for action in ["asklink-setup", "asklink-stage"] {
            let op =
                crate::actions::Action::parse(action, crate::flatpak::Scope::User, "").unwrap();
            assert!(op.can_cancel());
        }
        assert!(
            setup(None, &cancelled)
                .unwrap_err()
                .to_string()
                .contains("cancel")
        );
        assert!(
            stage_cancellable(None, &cancelled)
                .unwrap_err()
                .to_string()
                .contains("cancel")
        );
        assert!(
            read_package(io::empty(), &cancelled)
                .unwrap_err()
                .to_string()
                .contains("cancel")
        );
        let proc = tempfile::tempdir().unwrap();
        let program = proc.path().join("AskLink");
        fs::write(&program, b"test file, never executed").unwrap();
        let id = program.metadata().unwrap();
        let pid = proc.path().join("712");
        fs::create_dir(&pid).unwrap();
        assert!(require_stopped(proc.path(), id.uid(), &id).is_ok());
        std::os::unix::fs::symlink(&program, pid.join("exe")).unwrap();
        assert!(require_stopped(proc.path(), id.uid(), &id).is_err());
        assert_eq!(fs::read(&program).unwrap(), b"test file, never executed");
    }

    #[test]
    fn menu_collision_and_post_move_verification_failure_roll_back_both_paths() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let uid = home.metadata().unwrap().uid();
        let root = store(home, uid, true).unwrap();
        let apps = applications(home, uid, true).unwrap();
        let entry = pinned(&apps).join(ENTRY);
        let source = pinned(&root).join(PARKED);
        let target = pinned(&root).join(STAGED);
        fs::DirBuilder::new().mode(0o700).create(&source).unwrap();
        let id = source.metadata().unwrap();
        fs::write(source.join("unexpected"), b"preserve").unwrap();
        fs::write(&entry, b"foreign").unwrap();
        let install = || switch_install(home, uid, &root, &source, &id, true);
        assert_eq!(install().unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&entry).unwrap(), b"foreign");
        assert!(!target.exists());
        same_object(&source, &id).unwrap();
        fs::remove_file(&entry).unwrap();
        // With a free menu name both renames succeed, but the unexpected file
        // makes the final verification fail. Neither name may be left live.
        assert!(install().is_err());
        assert!(!entry.exists() && !target.exists());
        same_object(&source, &id).unwrap();
        assert_eq!(fs::read(source.join("unexpected")).unwrap(), b"preserve");
        exact(&root, &[PARKED]).unwrap();
        fs::rename(&source, &target).unwrap();
        fs::write(&entry, menu_text(home).unwrap()).unwrap();
        fs::set_permissions(&entry, fs::Permissions::from_mode(0o600)).unwrap();
        let previous = entry.metadata().unwrap();
        assert!(switch_install(home, uid, &root, &target, &id, false).is_err());
        same_object(&entry, &previous).unwrap();
        same_object(&target, &id).unwrap();
        check_entry(&apps, home, uid).unwrap();
        exact(&root, &[STAGED]).unwrap();
    }

    #[test]
    fn asklink_archive_refuses_non_deb_and_incomplete_members() {
        assert!(data_tar(b"random").is_err());
        assert!(data_tar(b"!<arch>\n").is_err());
    }

    #[test]
    #[ignore = "needs an exact vendor archive; never runs it"]
    fn asklink_actual_vendor_package_stages_without_installing_or_overwriting() {
        let path = env::var_os("TOOLBOX_ASKLINK_PACKAGE").unwrap();
        let bytes = fs::read(path).unwrap();
        assert_eq!(bytes.len(), LENGTH);
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), DIGEST);
        let root = tempfile::tempdir().unwrap();
        let extract = || unpack(root.path(), data_tar(&bytes).unwrap()).unwrap();
        let dest = publish(extract(), root.path(), "asklink").unwrap();
        assert_eq!(
            fs::metadata(dest.join("AskLink")).unwrap().len(),
            FILES[0].1
        );
        assert_eq!(
            fs::metadata(dest.join("SkinSources/Fonts/SC/Noto_Sans_SC.pack"))
                .unwrap()
                .len(),
            FILES[1].1
        );
        assert!(dest.join("SOURCE.txt").is_file());
        assert!(!dest.join("usr").exists());
        assert!(publish(extract(), root.path(), "asklink").is_err());
    }
}
