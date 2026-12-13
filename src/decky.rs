//! Local package operations for a Decky installation accessible to the current user.
use crate::safe_fs;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
};

mod vendor;

const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 2048;
const MANIFEST: &str = "plugin.json";
const BACKUPS: &str = ".steamos-toolbox-plugin-backups";

#[derive(Clone, Debug)]
pub enum Operation {
    Install,
    Update,
    Remove,
    Restore,
}

#[derive(Clone, Debug)]
pub struct Request {
    op: Operation,
    folder: String,
    archive: Option<PathBuf>,
    sha: Option<String>,
    expected_manifest: Option<String>,
    pinned: Option<&'static vendor::Release>,
}

pub fn folder_name(s: &str) -> bool {
    (1..=120).contains(&s.len())
        && !s.ends_with(' ')
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_' | b'.'))
}

/// Only suggest folders that the existing local operation accepts. The name
/// displayed by a plugin manifest is not necessarily its directory name.
pub fn local_folders() -> (Vec<String>, Vec<String>) {
    let Some(home) = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return Default::default();
    };
    folders_in(&home, unsafe { libc::geteuid() })
}

fn folders_in(home: &Path, uid: u32) -> (Vec<String>, Vec<String>) {
    let base = home.join("homebrew");
    if real_owned(home, uid, 0o022).is_err() || real_owned(&base, uid, 0o022).is_err() {
        return Default::default();
    }
    let list = |leaf, mode| {
        let dir = base.join(leaf);
        if real_owned(&dir, uid, mode).is_err() {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names = entries
            .take(256)
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                if !folder_name(&name) {
                    return None;
                }
                real_plugin(&entry.path(), uid).ok()?;
                name_in(&entry.path()).ok()?;
                Some(name)
            })
            .collect::<Vec<_>>();
        names.sort_unstable();
        names
    };
    (list("plugins", 0o022), list(BACKUPS, 0o077))
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        if matches!(op, "decky-vendor-install" | "decky-vendor-update") {
            let (id, path) = target
                .split_once('@')
                .ok_or("Use lsfg@/absolute/package.zip or framegen@/absolute/package.zip.")?;
            let release =
                vendor::get(id).ok_or("Choose the pinned LSFG-VK or Framegen release.")?;
            let mut request = Self::install_from_store(
                release.folder,
                PathBuf::from(path),
                release.sha.into(),
                release.name,
                op == "decky-vendor-update",
            )
            .map_err(|_| "Expected an absolute path to the pinned release ZIP.")?;
            request.pinned = Some(release);
            return Ok(request);
        }
        let op = match op {
            "decky-plugin-install" => Operation::Install,
            "decky-plugin-update" => Operation::Update,
            "decky-plugin-remove" => Operation::Remove,
            "decky-plugin-restore" => Operation::Restore,
            _ => return Err("Unknown Decky plugin operation."),
        };
        let (folder, archive, sha) = if matches!(op, Operation::Install | Operation::Update) {
            let (folder, value) = target
                .split_once('@')
                .ok_or("Use FOLDER@/absolute/package.zip#SHA256.")?;
            let (file, sha) = value
                .rsplit_once('#')
                .ok_or("Supply the expected 64-digit SHA-256.")?;
            let file = PathBuf::from(file);
            if !file.is_absolute()
                || file.extension().and_then(|e| e.to_str()) != Some("zip")
                || sha.len() != 64
                || !sha.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Use an absolute ZIP path and a 64-digit SHA-256.");
            }
            (folder, Some(file), Some(sha.to_ascii_lowercase()))
        } else {
            (target, None, None)
        };
        if !folder_name(folder) {
            return Err("Use the exact Decky plugin directory name, not a path.");
        }
        Ok(Self {
            op,
            folder: folder.into(),
            archive,
            sha,
            expected_manifest: None,
            pinned: None,
        })
    }

    pub(crate) fn install_from_store(
        folder: &str,
        file: PathBuf,
        sha: String,
        expected_name: &str,
        update: bool,
    ) -> io::Result<Self> {
        let mut request = Self::parse(
            if update {
                "decky-plugin-update"
            } else {
                "decky-plugin-install"
            },
            &format!("{folder}@{}#{sha}", file.display()),
        )
        .map_err(io::Error::other)?;
        request.expected_manifest = Some(expected_name.into());
        Ok(request)
    }

    pub fn describe(&self, en: bool) -> String {
        let f = &self.folder;
        let (zh, en_text) = match self.op {
            Operation::Install => (
                format!("安装本地已核对 SHA-256 的插件 ZIP 到 {f}，不覆盖旧插件。"),
                format!(
                    "Install the local plugin ZIP with the supplied SHA-256 into {f}; do not overwrite."
                ),
            ),
            Operation::Update => (
                format!("更新 {f}；先保留现有插件目录，确认插件清单名称一致。"),
                format!(
                    "Update {f} only if the manifest name matches, retaining the previous directory."
                ),
            ),
            Operation::Remove => (
                format!("将 {f} 移出插件目录并保留备份；不删插件设置。"),
                format!(
                    "Remove {f} from the plugin directory by retaining a backup; do not delete settings."
                ),
            ),
            Operation::Restore => (
                format!("恢复 {f} 的备份；若是同名插件更新回滚，则交换两份目录并保留当前版本。"),
                format!(
                    "Restore the backup of {f}; atomically swap matching installed and backup versions without deleting either."
                ),
            ),
        };
        if let Some(release) = self.pinned {
            return if en {
                format!(
                    "{en_text} Requires official {} v{} and its intact embedded binaries. No network, plugin execution, elevation or service start. Decky must be stopped.",
                    release.name, release.version
                )
            } else {
                format!(
                    "{zh} 使用官方 {} v{} 及包内已校验文件；不联网、不运行插件、不提权、不启动服务。请先停止 Decky。",
                    release.name, release.version
                )
            };
        }
        if en {
            format!(
                "{en_text} Decky must be inactive; runs without elevation. A checksum confirms bytes, not trust: use a package you trust."
            )
        } else {
            format!("{zh} 需先停用 Decky 服务，无提权。校验值只确认文件一致，不代表来源可信。")
        }
    }

    pub fn execute(&self) -> io::Result<PathBuf> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other("Run the Toolbox as a regular user."));
        }
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("Absolute HOME is required."))?
            .canonicalize()?;
        require_inactive()?;
        self.execute_in(&home, uid)
    }

    fn execute_in(&self, home: &Path, uid: u32) -> io::Result<PathBuf> {
        let base = home.join("homebrew");
        let plugins = base.join("plugins");
        for path in [home, base.as_path(), plugins.as_path()] {
            real_owned(path, uid, 0o022)?;
        }
        let active = plugins.join(&self.folder);
        let backups = base.join(BACKUPS);
        if !matches!(self.op, Operation::Install) {
            match fs::DirBuilder::new().mode(0o700).create(&backups) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            real_owned(&backups, uid, 0o077)?;
        }
        let saved = backups.join(&self.folder);
        match self.op {
            Operation::Remove => {
                real_plugin(&active, uid)?;
                name_in(&active)?;
                safe_fs::rename_new(&active, &saved)?;
                Ok(saved)
            }
            Operation::Restore => {
                real_plugin(&saved, uid)?;
                let saved_name = name_in(&saved)?;
                match fs::symlink_metadata(&active) {
                    Ok(_) => {
                        real_plugin(&active, uid)?;
                        if name_in(&active)? != saved_name {
                            return Err(io::Error::other("Cannot swap two different plugins."));
                        }
                        safe_fs::rename_exchange(&saved, &active)?;
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        safe_fs::rename_new(&saved, &active)?
                    }
                    Err(e) => return Err(e),
                }
                Ok(active)
            }
            Operation::Install | Operation::Update => {
                let zip = self
                    .archive
                    .as_ref()
                    .ok_or_else(|| io::Error::other("Missing archive."))?;
                let hash = self
                    .sha
                    .as_deref()
                    .ok_or_else(|| io::Error::other("Missing expected hash."))?;
                let stage = tempfile::Builder::new()
                    .prefix(".toolbox-plugin-")
                    .tempdir_in(&base)?;
                fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o700))?;
                let src = unpack(zip, hash, self.pinned.map(|r| r.size), stage.path())?;
                let imported = name_in(&src)?;
                if self
                    .expected_manifest
                    .as_ref()
                    .is_some_and(|name| name != &imported)
                {
                    return Err(io::Error::other(
                        "Package manifest name does not match the official catalogue.",
                    ));
                }
                if let Some(release) = self.pinned {
                    vendor::verify(&src, release)?;
                } else {
                    reject_remote_dependencies(&src)?;
                }
                if matches!(self.op, Operation::Install) {
                    safe_fs::rename_new(&src, &active)?;
                } else {
                    real_plugin(&active, uid)?;
                    if name_in(&active)? != imported {
                        return Err(io::Error::other(
                            "Archive plugin name differs from the installed plugin.",
                        ));
                    }
                    safe_fs::rename_new(&active, &saved)?;
                    if let Err(err) = safe_fs::rename_new(&src, &active) {
                        if safe_fs::rename_new(&saved, &active).is_err() {
                            return Err(io::Error::other(
                                "Update failed; previous plugin is still in its backup directory.",
                            ));
                        }
                        return Err(err);
                    }
                }
                Ok(active)
            }
        }
    }
}

use std::os::unix::fs::DirBuilderExt;

fn real_owned(path: &Path, uid: u32, forbidden_mode: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & forbidden_mode != 0 {
        return Err(io::Error::other(
            "Not a real, user-owned Decky directory with safe permissions.",
        ));
    }
    Ok(())
}

// Standard Decky may chown the top-level plugin directory to its service
// account. Rename only through verified user-owned parent directories.
fn real_plugin(path: &Path, uid: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir()
        || !matches!(m.uid(), owner if owner == 0 || owner == uid)
        || m.mode() & 0o022 != 0
    {
        return Err(io::Error::other(
            "Plugin is not a real directory with expected ownership and permissions.",
        ));
    }
    Ok(())
}

pub(crate) fn check_installation_ready() -> io::Result<()> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(io::Error::other("Run the Toolbox as a regular user."));
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Absolute HOME is required."))?
        .canonicalize()?;
    let homebrew = home.join("homebrew");
    for p in [home, homebrew.clone(), homebrew.join("plugins")] {
        real_owned(&p, uid, 0o022)?;
    }
    require_inactive()
}

fn require_inactive() -> io::Result<()> {
    let official = crate::decky_service::state(false, "plugin_loader.service")?;
    let toolbox = crate::decky_service::state(true, crate::decky_service::UNIT)?;
    if !(official.loaded || toolbox.loaded) || !official.inactive || !toolbox.inactive {
        return Err(io::Error::other(
            "Stop the installed Decky Loader before changing plugin files.",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct Info {
    name: String,
    author: String,
    flags: Vec<String>,
}

fn name_in(dir: &Path) -> io::Result<String> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(MANIFEST))?;
    let len = f.metadata()?;
    if !len.is_file() || len.len() > 65536 {
        return Err(io::Error::other("Invalid Decky plugin manifest."));
    }
    let mut body = Vec::new();
    f.take(65537).read_to_end(&mut body)?;
    if body.len() > 65536 {
        return Err(io::Error::other("Decky plugin manifest too large."));
    }
    let info: Info = serde_json::from_slice(&body).map_err(io::Error::other)?;
    if info.name.trim().is_empty()
        || info.name.len() > 256
        || info.name.chars().any(char::is_control)
    {
        return Err(io::Error::other("Invalid name in plugin manifest."));
    }
    if info.author.trim().is_empty()
        || info
            .flags
            .iter()
            .any(|flag| flag.eq_ignore_ascii_case("root"))
    {
        return Err(io::Error::other(
            "This workflow only manages non-root plugins with complete manifests.",
        ));
    }
    Ok(info.name)
}

fn reject_remote_dependencies(dir: &Path) -> io::Result<()> {
    let p = dir.join("package.json");
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let m = file.metadata()?;
    if !m.is_file() || m.len() > 65536 {
        return Err(io::Error::other("Invalid Decky package metadata."));
    }
    let mut body = Vec::new();
    file.take(65537).read_to_end(&mut body)?;
    if body.len() > 65536 {
        return Err(io::Error::other("Decky package metadata too large."));
    }
    let package: serde_json::Value = serde_json::from_slice(&body).map_err(io::Error::other)?;
    if package
        .get("remote_binary")
        .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
    {
        return Err(io::Error::other(
            "This offline package workflow cannot provision remote binaries.",
        ));
    }
    Ok(())
}

fn unpack(
    archive: &Path,
    sha: &str,
    expected_bytes: Option<u64>,
    stage: &Path,
) -> io::Result<PathBuf> {
    let source = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(archive)?;
    let m = source.metadata()?;
    if !m.is_file() || m.len() > MAX_ARCHIVE || expected_bytes.is_some_and(|bytes| m.len() != bytes)
    {
        return Err(io::Error::other("ZIP is not a regular bounded file."));
    }
    // Hash the exact private copy that is later extracted, not a re-opened input.
    let mut zipped = tempfile::tempfile_in(stage)?;
    let mut source = source.take(MAX_ARCHIVE + 1);
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut count = 0u64;
    loop {
        let n = source.read(&mut buf)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > MAX_ARCHIVE {
            return Err(io::Error::other("ZIP grew beyond the size limit."));
        }
        hash.update(&buf[..n]);
        zipped.write_all(&buf[..n])?;
    }
    if expected_bytes.is_some_and(|bytes| bytes != count) || format!("{:x}", hash.finalize()) != sha
    {
        return Err(io::Error::other("SHA-256 mismatch."));
    }
    zipped.seek(SeekFrom::Start(0))?;
    let mut archive = zip::ZipArchive::new(zipped).map_err(io::Error::other)?;
    if archive.is_empty() || archive.len() > MAX_ENTRIES {
        return Err(io::Error::other("Invalid ZIP entry count."));
    }
    let payload = stage.join("payload");
    fs::create_dir(&payload)?;
    let mut paths = HashSet::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(io::Error::other)?;
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| io::Error::other("Unsafe path in ZIP."))?;
        if relative.components().count()>24 || relative.components().any(|c|!matches!(c,Component::Normal(s) if s.to_str().is_some_and(|t| !t.is_empty() && !t.contains('\\') && !t.chars().any(char::is_control)))) {
            return Err(io::Error::other("Unsupported ZIP path."));
        }
        if !paths.insert(relative.clone()) {
            return Err(io::Error::other("Duplicate ZIP path."));
        }
        let mode = entry
            .unix_mode()
            .unwrap_or(if entry.is_dir() { 0o755 } else { 0o644 });
        let ty = mode & 0o170000;
        if ty != 0 && ty != if entry.is_dir() { 0o040000 } else { 0o100000 } {
            return Err(io::Error::other(
                "Links and nonregular ZIP entries are not supported.",
            ));
        }
        total = total
            .checked_add(entry.size())
            .ok_or_else(|| io::Error::other("ZIP size overflow."))?;
        if total > MAX_UNPACKED {
            return Err(io::Error::other("ZIP uncompressed size exceeds the limit."));
        }
        let out = payload.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(out)?;
        } else {
            fs::create_dir_all(
                out.parent()
                    .ok_or_else(|| io::Error::other("Missing ZIP parent."))?,
            )?;
            let expected = entry.size();
            let mut target = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600 | (mode & 0o100))
                .open(out)?;
            let copied = io::copy(&mut entry.take(expected + 1), &mut target)?;
            if copied != expected {
                return Err(io::Error::other("ZIP entry length mismatch."));
            }
        }
    }
    if payload.join(MANIFEST).is_file() {
        return Ok(payload);
    }
    let found = fs::read_dir(&payload)?.collect::<io::Result<Vec<_>>>()?;
    if found.len() == 1
        && found[0].file_type()?.is_dir()
        && found[0].path().join(MANIFEST).is_file()
    {
        return Ok(found[0].path());
    }
    Err(io::Error::other(
        "Expected one Decky plugin (plugin.json at root or inside one folder).",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn archive(
        home: &Path,
        filename: &str,
        version: &str,
        flags: &str,
        extras: &str,
    ) -> (PathBuf, String) {
        let path = home.join(filename);
        let mut z = ZipWriter::new(fs::File::create(&path).unwrap());
        let opts = SimpleFileOptions::default();
        z.start_file("upstream/plugin.json", opts).unwrap();
        write!(
            z,
            r#"{{"name":"Sample","author":"Upstream","flags":{flags}}}"#
        )
        .unwrap();
        z.start_file("upstream/package.json", opts).unwrap();
        write!(z, r#"{{"version":"{version}"{extras}}}"#).unwrap();
        z.finish().unwrap();
        let sha = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
        (path, sha)
    }

    #[test]
    fn installs_updates_removes_and_restores_exactly_one_plugin() {
        let h = tempfile::tempdir().unwrap();
        let home = h.path();
        let uid = unsafe { libc::geteuid() };
        fs::create_dir_all(home.join("homebrew/plugins/Unrelated")).unwrap();
        let (p, sha) = archive(home, "one.zip", "1", "[]", "");
        let install = Request::parse(
            "decky-plugin-install",
            &format!("Sample@{}#{sha}", p.display()),
        )
        .unwrap();
        let active = install.execute_in(home, uid).unwrap();
        std::os::unix::fs::symlink(&active, home.join("homebrew/plugins/Fake")).unwrap();
        assert_eq!(folders_in(home, uid), (vec!["Sample".into()], vec![]));
        assert!(
            fs::read_to_string(active.join("package.json"))
                .unwrap()
                .contains(r#""version":"1""#)
        );
        assert!(install.execute_in(home, uid).is_err());
        let (p, sha) = archive(home, "two.zip", "2", "[]", "");
        let update = Request::parse(
            "decky-plugin-update",
            &format!("Sample@{}#{sha}", p.display()),
        )
        .unwrap();
        update.execute_in(home, uid).unwrap();
        assert_eq!(
            folders_in(home, uid),
            (vec!["Sample".into()], vec!["Sample".into()])
        );
        assert!(
            fs::read_to_string(active.join("package.json"))
                .unwrap()
                .contains(r#""version":"2""#)
        );
        let restore = Request::parse("decky-plugin-restore", "Sample").unwrap();
        restore.execute_in(home, uid).unwrap();
        assert!(
            fs::read_to_string(active.join("package.json"))
                .unwrap()
                .contains(r#""version":"1""#)
        );
        restore.execute_in(home, uid).unwrap(); // redo the update, still retaining the old version
        assert!(
            fs::read_to_string(active.join("package.json"))
                .unwrap()
                .contains(r#""version":"2""#)
        );
        let remove = Request::parse("decky-plugin-remove", "Sample").unwrap();
        assert!(remove.execute_in(home, uid).is_err()); // old version already backed up
        let old = home.join("homebrew").join(BACKUPS).join("Sample");
        assert!(
            fs::read_to_string(old.join("package.json"))
                .unwrap()
                .contains(r#""version":"1""#)
        );
        fs::rename(&old, home.join("older-saved")).unwrap(); // fixture only: clear the single reserved slot
        let saved = remove.execute_in(home, uid).unwrap();
        assert!(!active.exists() && saved.exists());
        Request::parse("decky-plugin-restore", "Sample")
            .unwrap()
            .execute_in(home, uid)
            .unwrap();
        assert!(
            active.is_dir() && !saved.exists() && home.join("homebrew/plugins/Unrelated").is_dir()
        );
    }

    #[test]
    fn refuses_wrong_hash_root_plugin_external_binaries_and_path_traversal() {
        let h = tempfile::tempdir().unwrap();
        let home = h.path();
        let uid = unsafe { libc::geteuid() };
        fs::create_dir_all(home.join("homebrew/plugins")).unwrap();
        let (p, good) = archive(home, "ordinary.zip", "1", "[]", "");
        let mismatch = Request::install_from_store(
            "Sample",
            p.clone(),
            good.clone(),
            "Wrong manifest name",
            false,
        )
        .unwrap();
        assert!(mismatch.execute_in(home, uid).is_err());
        assert!(!home.join("homebrew/plugins/Sample").exists());
        let bad_hash = Request::parse(
            "decky-plugin-install",
            &format!("Sample@{}#{}", p.display(), "0".repeat(64)),
        )
        .unwrap();
        assert!(bad_hash.execute_in(home, uid).is_err());
        for (file, flags, extras) in [
            ("root.zip", r#"["root"]"#, ""),
            (
                "remote.zip",
                "[]",
                r#","remote_binary":[{"url":"https://example.com/a"}]"#,
            ),
        ] {
            let (p, sha) = archive(home, file, "1", flags, extras);
            let req = Request::parse(
                "decky-plugin-install",
                &format!("Sample@{}#{sha}", p.display()),
            )
            .unwrap();
            assert!(req.execute_in(home, uid).is_err());
        }
        assert!(!home.join("homebrew/plugins/Sample").exists());
        assert!(
            Request::parse(
                "decky-plugin-install",
                &format!("../Sample@{}#{good}", p.display())
            )
            .is_err()
        );
        let unsafe_zip = home.join("bad.zip");
        let mut w = ZipWriter::new(fs::File::create(&unsafe_zip).unwrap());
        w.start_file("../escape", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"bad").unwrap();
        w.finish().unwrap();
        let sha = format!("{:x}", Sha256::digest(fs::read(&unsafe_zip).unwrap()));
        assert!(unpack(&unsafe_zip, &sha, None, home).is_err());
    }
}
