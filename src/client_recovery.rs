//! Desktop emergency recovery is an exact set of user-owned moves, not a
//! Steam shutdown script. A receipt is durable before the first rename.
//! Neither recovery nor its inverse removes data or starts a process.
use crate::{maintenance, safe_fs};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};

const ROOT: &str = ".steamos-toolbox-recovery";
const RECEIPT: &str = "receipt-v1.json";
const FLATPAK: &str = ".var/app/com.valvesoftware.Steam";
const CACHE: &[(&str, &str)] = &[
    ("cef", ".local/share/Steam/.cef-cache"),
    ("html", ".local/share/Steam/config/htmlcache"),
    ("http", ".local/share/Steam/appcache/httpcache"),
    ("browser", ".cache/Steam/htmlcache"),
];
const CONFIG: &[(&str, &str)] = &[
    ("config.vdf", ".local/share/Steam/config/config.vdf"),
    ("registry.vdf", ".local/share/Steam/registry.vdf"),
    ("user-registry.vdf", ".steam/registry.vdf"),
];
const GAMESCOPE: &[(&str, &str)] = &[
    ("config", ".config/gamescope"),
    ("session", ".config/gamescope-session"),
    ("data", ".local/share/gamescope"),
];

#[derive(Clone, Copy, Debug)]
pub struct Request {
    group: &'static str,
    paths: &'static [(&'static str, &'static str)],
    flatpak: bool,
    restore: bool,
}

impl Request {
    pub fn parse(op: &str) -> Result<Self, &'static str> {
        let flatpak = op.ends_with("-flatpak");
        let op = op.strip_suffix("-flatpak").unwrap_or(op);
        let (group, paths) = match op {
            "steam-cache-reset" | "steam-cache-restore" => (
                if flatpak {
                    "flatpak-cache"
                } else {
                    "steam-cache"
                },
                CACHE,
            ),
            "steam-config-reset" | "steam-config-restore" => (
                if flatpak {
                    "flatpak-config"
                } else {
                    "steam-config"
                },
                CONFIG,
            ),
            "gamescope-reset" | "gamescope-restore" if !flatpak => ("gamescope", GAMESCOPE),
            _ => return Err("Unknown client recovery action."),
        };
        Ok(Self {
            group,
            paths,
            flatpak,
            restore: op.ends_with("-restore"),
        })
    }

    fn relative(&self, slot: usize) -> PathBuf {
        let path = self.paths[slot].1;
        if !self.flatpak {
            return PathBuf::from(path);
        }
        // As in the Proton and cache tools, the host sees Flatpak's XDG
        // directories under data/ and cache/, not .local/share/ and .cache/.
        let root = Path::new(FLATPAK);
        if let Some(data) = path.strip_prefix(".local/share/") {
            root.join("data").join(data)
        } else if let Some(cache) = path.strip_prefix(".cache/") {
            root.join("cache").join(cache)
        } else {
            root.join(path)
        }
    }

    pub fn describe(&self, english: bool) -> String {
        let title = if self.group == "gamescope" {
            "Gamescope"
        } else if self.flatpak {
            "Flatpak Steam"
        } else if english {
            "Native Steam"
        } else {
            "原生 Steam"
        };
        let change = match (self.restore, english) {
            (false, true) if self.group == "gamescope" => {
                "Back up and reset the listed session settings that exist. Display settings may change."
            }
            (false, false) if self.group == "gamescope" => {
                "只移出并备份下面已有的会话设置。显示设置可能会改变。"
            }
            (false, true) => {
                "Back up and reset only the listed items that exist. You may need to sign in again."
            }
            (false, false) => "只移出并备份下面已有的项目。可能需要重新登录。",
            (true, true) => {
                "Restore only the recorded items. Any replacement data is moved to a separate private backup."
            }
            (true, false) => "仅恢复有记录的项目。新生成的内容会单独备份，不覆盖。",
        };
        let caution = if english {
            "Quit Steam, games and Gamescope first. No restart. No games, saves or Proton prefixes are moved."
        } else {
            "先退出 Steam、游戏与 Gamescope。不自动重启，不移动游戏、存档或 Proton 前缀。"
        };
        let paths = (0..self.paths.len())
            .map(|i| format!("~/{}", self.relative(i).display()))
            .collect::<Vec<_>>()
            .join("\n");
        let backup = if english { "Backup" } else { "备份" };
        format!(
            "{title} · {change}\n{caution}\n{paths}\n\n{backup}: ~/{ROOT}/{}",
            self.group
        )
    }

    pub(crate) fn execute(self) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 || uid != unsafe { libc::getuid() } {
            return Err(refuse(
                "Run recovery as your regular desktop user, not root.",
            ));
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| refuse("No HOME directory."))?;
        self.apply(&home, uid, require_desktop)
    }

    fn apply(
        self,
        home: &Path,
        uid: u32,
        mut idle: impl FnMut() -> io::Result<()>,
    ) -> io::Result<String> {
        idle()?;
        if !home.is_absolute() || home == Path::new("/") || home.canonicalize()? != home {
            return Err(refuse("Recovery requires a canonical home directory."));
        }
        let base = directory(home, uid, false)?;
        let disk = base.metadata()?.dev();
        let root = home.join(ROOT);
        maintenance::reject_mounts(&root, &[])?;
        // Serialize reset and rollback, including the gap before creating the first receipt.
        base.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => refuse("Another recovery operation is active."),
            fs::TryLockError::Error(err) => err,
        })?;
        let stored = root.join(self.group);
        let mut work = Vec::new();
        let mut entries = Vec::new();
        let store = if self.restore {
            let area = directory(&at(&base, ROOT), uid, true).map_err(missing_backup)?;
            let store = directory(&at(&area, self.group), uid, true).map_err(missing_backup)?;
            let receipt = read_receipt(&store, uid, self)?;
            for entry in receipt.entries {
                // Only the slot number comes from disk. Never follow a path in a receipt.
                let item = Item::open(home, &base, self, entry.slot, uid, disk)?;
                let live = item.identity(&item.live(), uid, disk)?;
                let saved = item.identity(&item.saved(&store), uid, disk)?;
                // A prior reset/restore may have been interrupted. Skip original
                // items already in place, not arbitrary missing backup files.
                if live.as_ref() == Some(&entry.id) {
                    continue;
                }
                if saved.as_ref() != Some(&entry.id) {
                    return Err(refuse(
                        "A recovery backup is missing or has changed. Inspect the private backup before retrying.",
                    ));
                }
                work.push(Move { item, live, saved });
            }
            (area, store)
        } else {
            for slot in 0..self.paths.len() {
                let item = match Item::open(home, &base, self, slot, uid, disk) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    item => item?,
                };
                if let Some(id) = item.identity(&item.live(), uid, disk)? {
                    entries.push(Entry {
                        slot,
                        id: id.clone(),
                    });
                    work.push(Move {
                        item,
                        live: Some(id),
                        saved: None,
                    });
                }
            }
            if work.is_empty() {
                return Err(refuse(
                    "No matching local state was found. Check the client and try Restore if you have already reset it.",
                ));
            }
            idle()?;
            let location = at(&base, ROOT);
            match fs::DirBuilder::new().mode(0o700).create(&location) {
                Ok(()) => base.sync_all()?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
            let area = directory(&location, uid, true)?;
            let store = publish(&area, self, uid, entries)?;
            (area, store)
        };
        let (area, folder) = store;
        let verify_store = || -> io::Result<()> {
            for (parent, path) in [(&area, &root), (&folder, &stored)] {
                let current = directory(path, uid, true)?.metadata()?;
                if current.dev() != disk || current.ino() != parent.metadata()?.ino() {
                    return Err(refuse("The recovery folder changed during the operation."));
                }
            }
            maintenance::reject_mounts(&root, &[])
        };
        for (i, step) in work.iter().enumerate() {
            let result = idle()
                .and_then(|()| verify_store())
                .and_then(|()| step.rename(&folder, uid, disk, false));
            if let Err(e) = result {
                let mut reversed = true;
                for prior in work[..i].iter().rev() {
                    if idle()
                        .and_then(|()| verify_store())
                        .and_then(|()| prior.rename(&folder, uid, disk, true))
                        .and_then(|()| prior.sync(&folder))
                        .and_then(|()| prior.verify(&folder, uid, disk, false))
                        .is_err()
                    {
                        reversed = false;
                        break;
                    }
                }
                if reversed
                    && (self.restore
                        || verify_store()
                            .and_then(|()| retire(&area, self.group))
                            .is_ok())
                {
                    if i == 0 {
                        return Err(e);
                    }
                    return Err(io::Error::other(format!(
                        "Recovery stopped; {i} prior move(s) reversed: {e}"
                    )));
                }
                return Err(unfinished(&stored, e));
            }
            // The new state might already be visible even if sync fails.
            // Preserve the journal rather than reporting an unverified success.
            step.sync(&folder)
                .and_then(|()| step.verify(&folder, uid, disk, true))
                .map_err(|e| unfinished(&stored, e))?;
        }
        // Never retire the last receipt or claim success if the client was
        // started while the final move was in progress.
        idle()
            .and_then(|()| verify_store())
            .map_err(|e| unfinished(&stored, e))?;
        if self.restore {
            let after = retire(&area, self.group).map_err(|e| unfinished(&stored, e))?;
            let result = if work.is_empty() {
                "Original items were already in place. Closed the pending recovery record.".into()
            } else {
                format!("Restored {} item(s).", work.len())
            };
            Ok(format!(
                "{result} Receipt and replacement data: {}",
                root.join(after).display()
            ))
        } else {
            Ok(format!(
                "Moved {} item(s) to {}",
                work.len(),
                stored.display()
            ))
        }
    }
}

fn refuse(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn missing_backup(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::NotFound {
        refuse("No pending recovery backup exists for this selection.")
    } else {
        e
    }
}

fn unfinished(path: &Path, err: io::Error) -> io::Error {
    io::Error::other(format!(
        "Recovery did not complete. Check {} and use Restore after quitting Steam and Gamescope. {err}",
        path.display()
    ))
}

fn require_desktop() -> io::Result<()> {
    safe_fs::require_steam_closed()?;
    if std::env::var_os("GAMESCOPE_WAYLAND_DISPLAY").is_some()
        || ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP"]
            .iter()
            .any(|var| {
                std::env::var(var).is_ok_and(|s| s.to_ascii_lowercase().contains("gamescope"))
            })
    {
        return Err(refuse(
            "Switch to Desktop Mode and close Steam and running games first.",
        ));
    }
    check_session_processes(Path::new("/proc"), unsafe { libc::geteuid() })
}

// A task can change its comm, and Linux truncates it at 15 bytes. Check
// the executable basename for our own processes too, without inspecting
// command lines, environment, Steam account files or stale PID files.
fn session_program(name: &[u8]) -> bool {
    let name = name
        .strip_suffix(b" (deleted)")
        .unwrap_or(name)
        .to_ascii_lowercase();
    matches!(name.as_slice(), b"steam" | b"steam.exe")
        || name.starts_with(b"steam.sh")
        || name.starts_with(b"steamwebhelper")
        || name.starts_with(b"steam-")
        || name.starts_with(b"gamescope")
}

fn check_session_processes(proc: &Path, uid: u32) -> io::Result<()> {
    let exited = |e: &io::Error| {
        e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
    };
    let active = || refuse("Close Steam and running games, then quit Gamescope before recovery.");
    for entry in fs::read_dir(proc)? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        match fs::read(entry.path().join("comm")) {
            Ok(name) if session_program(name.trim_ascii_end()) => return Err(active()),
            Err(e) if exited(&e) => continue,
            Err(e) => return Err(e),
            _ => (),
        }
        // Some protected desktop services expose a user-owned PID directory
        // but a root-owned exe. Use comm above for those; do not try to read
        // a link owned by another account.
        let exe = entry.path().join("exe");
        match fs::symlink_metadata(&exe) {
            Ok(meta) if meta.uid() != uid => continue,
            Err(e) if exited(&e) => continue,
            Err(e) => return Err(e),
            _ => (),
        }
        match fs::read_link(exe) {
            Ok(exe)
                if exe
                    .file_name()
                    .is_some_and(|name| session_program(name.as_encoded_bytes())) =>
            {
                return Err(active());
            }
            Err(e) if !exited(&e) => {
                return Err(io::Error::new(
                    e.kind(),
                    format!("Cannot confirm Steam and Gamescope are closed: {e}"),
                ));
            }
            _ => (),
        }
    }
    Ok(())
}

// Every rename below uses a pinned parent. Validate each component separately;
// opening a directory with O_NOFOLLOW protects only the last component.
fn at(parent: &File, leaf: &str) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", parent.as_raw_fd())).join(leaf)
}

fn directory(path: &Path, uid: u32, private: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.uid() != uid || meta.mode() & if private { 0o077 } else { 0o022 } != 0 {
        return Err(refuse("Expected an owned, non-shared recovery directory."));
    }
    Ok(file)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    inode: u64,
    born: Option<(u64, u32)>,
    modified: (i64, i64),
    size: u64,
}

struct Item {
    parent: File,
    path: PathBuf,
    name: &'static str,
}

impl Item {
    fn open(
        home: &Path,
        base: &File,
        request: Request,
        slot: usize,
        uid: u32,
        disk: u64,
    ) -> io::Result<Self> {
        let relative = request.relative(slot);
        let path = home.join(&relative);
        let parents = path
            .ancestors()
            .skip(1)
            .take_while(|p| *p != home)
            .collect::<Vec<_>>();
        maintenance::reject_mounts(&path, &parents)?;
        let mut parent = base.try_clone()?;
        for part in relative.parent().unwrap().iter() {
            parent = directory(&at(&parent, part.to_str().unwrap()), uid, false)?;
            if parent.metadata()?.dev() != disk {
                return Err(refuse("Recovery cannot cross filesystems."));
            }
        }
        Ok(Self {
            parent,
            path,
            name: request.paths[slot].0,
        })
    }

    fn live(&self) -> PathBuf {
        at(
            &self.parent,
            self.path.file_name().unwrap().to_str().unwrap(),
        )
    }

    fn saved(&self, folder: &File) -> PathBuf {
        at(folder, self.name)
    }

    fn identity(&self, path: &Path, uid: u32, disk: u64) -> io::Result<Option<Identity>> {
        let m = match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            meta => meta?,
        };
        let expected = if self.name.ends_with(".vdf") {
            m.is_file() && m.nlink() == 1
        } else {
            m.is_dir() && m.ino() != 256
        };
        if !expected || m.uid() != uid || m.dev() != disk || m.mode() & 0o6022 != 0 {
            return Err(io::Error::other(format!(
                "Refusing linked, shared, mounted or unexpected state: {}",
                self.path.display()
            )));
        }
        Ok(Some(Identity {
            inode: m.ino(),
            born: m
                .created()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| (d.as_secs(), d.subsec_nanos())),
            modified: (m.mtime(), m.mtime_nsec()),
            size: m.len(),
        }))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    slot: usize,
    id: Identity,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    group: String,
    entries: Vec<Entry>,
}

fn publish(area: &File, request: Request, uid: u32, entries: Vec<Entry>) -> io::Result<File> {
    let holding = tempfile::Builder::new()
        .prefix("pending-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(at(area, ""))?;
    let folder = directory(holding.path(), uid, true)?;
    let mut f = OpenOptions::new()
        .write(true)
        .mode(0o600)
        .create_new(true)
        .open(at(&folder, RECEIPT))?;
    serde_json::to_writer(
        &mut f,
        &Receipt {
            version: 1,
            group: request.group.into(),
            entries,
        },
    )
    .map_err(io::Error::other)?;
    f.sync_all()?;
    folder.sync_all()?;
    safe_fs::rename_new(holding.path(), &at(area, request.group)).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            refuse("A recovery backup already exists. Restore it before another reset.")
        } else {
            e
        }
    })?;
    let _ = holding.keep();
    area.sync_all()?;
    Ok(folder)
}

fn read_receipt(store: &File, uid: u32, request: Request) -> io::Result<Receipt> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(at(store, RECEIPT))?;
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != uid || m.nlink() != 1 || m.len() > 4096 || m.mode() & 0o077 != 0 {
        return Err(refuse("Unsafe recovery receipt."));
    }
    let r: Receipt = serde_json::from_reader(f.take(4097)).map_err(io::Error::other)?;
    if r.version != 1
        || r.group != request.group
        || r.entries.is_empty()
        || r.entries.iter().any(|e| e.slot >= request.paths.len())
        || r.entries.windows(2).any(|w| w[0].slot >= w[1].slot)
    {
        return Err(refuse("Unrecognized recovery receipt."));
    }
    Ok(r)
}

fn retire(area: &File, group: &str) -> io::Result<String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let name = format!("{group}-closed-{now}");
    safe_fs::rename_new(&at(area, group), &at(area, &name))?;
    area.sync_all()?;
    Ok(name)
}

struct Move {
    item: Item,
    live: Option<Identity>,
    saved: Option<Identity>,
}

impl Move {
    fn verify(&self, folder: &File, uid: u32, disk: u64, after: bool) -> io::Result<()> {
        let (live, saved) = if after {
            (&self.saved, &self.live)
        } else {
            (&self.live, &self.saved)
        };
        let parent = self.item.parent.metadata()?;
        let actual = fs::symlink_metadata(self.item.path.parent().unwrap())?;
        if parent.ino() != actual.ino()
            || parent.dev() != actual.dev()
            || self.item.identity(&self.item.live(), uid, disk)?.as_ref() != live.as_ref()
            || self
                .item
                .identity(&self.item.saved(folder), uid, disk)?
                .as_ref()
                != saved.as_ref()
        {
            return Err(refuse("Recovery state changed since preflight."));
        }
        Ok(())
    }

    fn rename(&self, folder: &File, uid: u32, disk: u64, reverse: bool) -> io::Result<()> {
        self.verify(folder, uid, disk, reverse)?;
        maintenance::reject_mounts(&self.item.path, &[])?;
        let live = self.item.live();
        let saved = self.item.saved(folder);
        if self.live.is_some() && self.saved.is_some() {
            safe_fs::rename_exchange(&live, &saved)
        } else if self.live.is_some() != reverse {
            safe_fs::rename_new(&live, &saved)
        } else {
            safe_fs::rename_new(&saved, &live)
        }
    }

    fn sync(&self, folder: &File) -> io::Result<()> {
        self.item.parent.sync_all()?;
        folder.sync_all()
    }
}

#[cfg(test)]
mod tests;
