//! System-wide unit, ordinary account. No privileged plugin execution.
//! Keep immutable versioned binaries. Only the unit selects the active version.
use super::{
    FRAGMENT, SYSTEM_DIR, UNIT, local_home, read_file, systemctl_clean_system, trusted_dir,
    valid_account,
};
use crate::safe_fs;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
};

const CACHE: &str = "var/lib/steamos-toolbox-decky";
const SAVED: &str = ".steamos-toolbox-decky-system.disabled";

#[derive(Clone, Copy, PartialEq, Debug)]
struct Release {
    tag: &'static str,
    size: u64,
    sha: &'static str,
}
const OLD: Release = Release {
    tag: "3.3.0",
    size: 34906704,
    sha: "e80d03e641d1766a33a817cb27ab8d2e0a4633685e5d27e4de948a6687526181",
};
const CURRENT: Release = Release {
    tag: "3.3.1",
    size: 35277600,
    sha: "7bb73b0502c49e7194f34f9ce4ddb6777764e9277d7a5e54665f66460d50c315",
};

#[derive(Debug, PartialEq, Clone, Copy)]
enum Change {
    Install,
    Update,
    Rollback,
    Remove,
    Restore,
}

#[derive(Debug)]
pub struct Request {
    change: Change,
    account: String,
}

fn error(message: &str) -> io::Error {
    io::Error::other(message.to_owned())
}

impl Request {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        let [op, name] = args else {
            return Err("Expected decky-system install|update|rollback|remove|restore ACCOUNT.");
        };
        if !valid_account(name) || name == "root" {
            return Err("Specify a regular local account.");
        };
        let change = match op.as_str() {
            "install" => Change::Install,
            "update" => Change::Update,
            "rollback" => Change::Rollback,
            "remove" => Change::Remove,
            "restore" => Change::Restore,
            _ => return Err("Unknown Decky system action."),
        };
        Ok(Self {
            account: name.clone(),
            change,
        })
    }
    pub fn describe(&self) -> String {
        let msg = match self.change {
            Change::Install => {
                "Install the disabled system unit with the official v3.3.1 or v3.3.0 PluginLoader from standard input."
            }
            Change::Update => {
                "Switch only a disabled Toolbox v3.3.0 unit to verified v3.3.1 from standard input."
            }
            Change::Rollback => {
                "Switch the disabled unit back to the retained verified v3.3.0 loader."
            }
            Change::Remove => {
                "Archive only the disabled Toolbox unit. Keep versioned binaries and user data."
            }
            Change::Restore => {
                "Restore the archived unit after checking its pinned loader. Do not enable it."
            }
        };
        format!(
            "{msg} Run as ordinary account {}. No root plugins, startup, Steam setting changes or daemon reload.",
            self.account
        )
    }
    pub fn apply(&self) -> io::Result<()> {
        if unsafe { libc::geteuid() } != 0
            || crate::system::inspect().host_os != crate::system::HostOs::SteamOs
        {
            return Err(error("Administrator access on SteamOS is required."));
        }
        let root = Path::new("/");
        trusted_dir(Path::new("/etc"), 0, 0o022)?;
        let passwd = read_file(Path::new("/etc/passwd"), 0, 1024 * 1024)?.0;
        let home = local_home(&passwd, &self.account)
            .ok_or_else(|| error("Expected a unique regular local account."))?;
        if home != Path::new("/home").join(&self.account) {
            return Err(error("Expected the standard local account home."));
        }
        let uid = passwd
            .lines()
            .find(|l| l.split(':').next() == Some(&self.account))
            .and_then(|l| l.split(':').nth(2)?.parse::<u32>().ok())
            .ok_or_else(|| error("Invalid account."))?;
        if passwd
            .lines()
            .filter(|l| l.split(':').nth(2).and_then(|v| v.parse::<u32>().ok()) == Some(uid))
            .count()
            != 1
        {
            return Err(error("Ambiguous UID."));
        }
        if self.change != Change::Remove {
            trusted_dir(Path::new("/home"), 0, 0o022)?;
            trusted_dir(&home, uid, 0o022)?;
            for user_unit in [UNIT, crate::decky_service::UNIT] {
                absent(&home.join(".config/systemd/user").join(user_unit))?;
                absent(&Path::new("/etc/systemd/user").join(user_unit))?;
            }
        }
        self.transact(root, 0, uid, io::stdin().lock(), check_manager)
    }

    fn unit(&self, uid: u32, r: Release) -> String {
        let home = format!("/home/{}", self.account);
        let tag = r.tag;
        format!(
            "# Managed by SteamOS Toolbox\n[Unit]\nDescription=Decky Loader {tag} for {}\nAfter=network.target\nRequiresMountsFor={home}\n\n[Service]\nType=simple\nUser={uid}\nWorkingDirectory={home}\nExecStart=/{CACHE}/PluginLoader-{tag}\nEnvironment=HOME={home}\nEnvironment=PRIVILEGED_PATH={home}/homebrew\nEnvironment=UNPRIVILEGED_PATH={home}/homebrew\nEnvironment=CHOWN_PLUGIN_PATH=0\nEnvironment=KEEP_SYSTEMD_SERVICE=1\nEnvironment=USE_CEF_CLOSE_WORKAROUND=0\nEnvironment=SERVER_HOST=127.0.0.1\nNoNewPrivileges=yes\nCapabilityBoundingSet=\nRestrictSUIDSGID=yes\nRestart=on-failure\nRestartSec=3\nTimeoutStopSec=15\n\n[Install]\nWantedBy=multi-user.target\n",
            self.account
        )
    }

    fn transact(
        &self,
        root: &Path,
        owner: u32,
        uid: u32,
        mut input: impl Read,
        mut guard: impl FnMut(bool) -> io::Result<()>,
    ) -> io::Result<()> {
        let present = matches!(
            self.change,
            Change::Update | Change::Rollback | Change::Remove
        );
        let units = root.join(SYSTEM_DIR.trim_start_matches('/'));
        for p in ["etc", "etc/systemd", "var", "var/lib"] {
            trusted_dir(&root.join(p), owner, 0o022)?;
        }
        let dir = trusted_dir(&units, owner, 0o022)?;
        if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let active = units.join(UNIT);
        let saved = units.join(SAVED);
        let cache = root.join(CACHE);
        for base in [
            "etc/systemd/system",
            "run/systemd/system",
            "usr/lib/systemd/system",
            "usr/local/lib/systemd/system",
        ] {
            let path = root.join(base);
            if path != units {
                absent(&path.join(UNIT))?;
            }
            absent(&path.join("plugin_loader.service.d"))?;
            absent(&path.join("multi-user.target.wants").join(UNIT))?;
        }
        guard(present)?;
        let current = if self.change == Change::Restore {
            &saved
        } else {
            &active
        };
        if !present {
            absent(&active)?;
        }
        if self.change != Change::Restore {
            absent(&saved)?;
        }
        let previous = if self.change != Change::Install {
            let text = read_file(current, owner, 4096)?.0;
            let release = [CURRENT, OLD]
                .into_iter()
                .find(|r| text == self.unit(uid, *r))
                .ok_or_else(|| error("Unrecognized system unit or account."))?;
            if self.change != Change::Remove {
                verify(&cache, owner, release)?;
            }
            Some(release)
        } else {
            None
        };
        let next = match (self.change, previous) {
            (Change::Install, None) | (Change::Update, Some(OLD)) => {
                let mut bytes = Vec::new();
                (&mut input)
                    .take(CURRENT.size + 1)
                    .read_to_end(&mut bytes)?;
                let selected = if self.change == Change::Install && bytes.len() as u64 == OLD.size {
                    OLD
                } else {
                    CURRENT
                };
                check_bytes(&bytes, selected)?;
                match fs::DirBuilder::new().mode(0o755).create(&cache) {
                    Ok(()) => {
                        fs::set_permissions(&cache, fs::Permissions::from_mode(0o755))?;
                        File::open(cache.parent().unwrap())?.sync_all()?;
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e),
                }
                cache_binary(&cache, owner, selected, &bytes)?;
                selected
            }
            (Change::Rollback, Some(CURRENT)) => {
                verify(&cache, owner, OLD)?;
                OLD
            }
            (Change::Remove | Change::Restore, Some(prior)) => {
                guard(present)?;
                if read_file(current, owner, 4096)?.0 != self.unit(uid, prior) {
                    return Err(error("System unit changed before archival or restore."));
                }
                if present {
                    safe_fs::rename_new(&active, &saved)?;
                } else {
                    safe_fs::rename_new(&saved, &active)?;
                }
                return dir.sync_all();
            }
            _ => return Err(error("Wrong source version for this operation.")),
        };
        let mut temp = tempfile::NamedTempFile::new_in(&units)?;
        temp.write_all(self.unit(uid, next).as_bytes())?;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o644))?;
        temp.as_file().sync_all()?;
        guard(present)?;
        if let Some(old) = previous {
            if read_file(&active, owner, 4096)?.0 != self.unit(uid, old) {
                return Err(error("System unit changed."));
            }
            safe_fs::rename_exchange(temp.path(), &active)?;
            let original = read_file(temp.path(), owner, 4096);
            if !matches!(original, Ok((ref text, _)) if text == &self.unit(uid, old)) {
                if safe_fs::rename_exchange(temp.path(), &active).is_err() {
                    let _ = temp.keep();
                }
                return Err(error(
                    "Concurrent unit change. Check the system unit before reload.",
                ));
            }
        } else {
            temp.persist_noclobber(active).map_err(|e| e.error)?;
        }
        dir.sync_all()
    }
}

fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(error(&format!(
            "Conflicting Decky path: {}",
            path.display()
        ))),
    }
}

fn check_manager(present: bool) -> io::Result<()> {
    let (ok, text) = systemctl_clean_system(&[
        "show",
        "--all",
        "--property=LoadState,ActiveState,UnitFileState,FragmentPath,DropInPaths,NeedDaemonReload,MainPID,ControlPID",
        UNIT,
    ])?;
    validate_manager(present, ok, &text)
}

fn validate_manager(present: bool, ok: bool, text: &str) -> io::Result<()> {
    let expected = if present {
        ("loaded", "disabled", FRAGMENT)
    } else {
        ("not-found", "", "")
    };
    if (present && !ok)
        || [
            ("LoadState", expected.0),
            ("UnitFileState", expected.1),
            ("FragmentPath", expected.2),
            ("ActiveState", "inactive"),
            ("DropInPaths", ""),
            ("NeedDaemonReload", "no"),
            ("MainPID", "0"),
            ("ControlPID", "0"),
        ]
        .iter()
        .any(|(key, value)| {
            let mut fields = text
                .lines()
                .filter_map(|line| line.split_once('='))
                .filter(|(k, _)| k == key);
            fields.next().map(|(_, v)| v) != Some(*value) || fields.next().is_some()
        })
    {
        return Err(error(
            "Require an absent or stopped, disabled, unmodified system unit with fresh manager state.",
        ));
    }
    Ok(())
}

fn check_bytes(bytes: &[u8], r: Release) -> io::Result<()> {
    if bytes.len() as u64 != r.size || format!("{:x}", Sha256::digest(bytes)) != r.sha {
        return Err(error("Expected the exact pinned Decky PluginLoader."));
    }
    Ok(())
}

fn verify(cache: &Path, owner: u32, r: Release) -> io::Result<()> {
    let dir = trusted_dir(cache, owner, 0o022)?;
    if dir.metadata()?.mode() & 0o7777 != 0o755 {
        return Err(error("Expected a mode 0755 Decky cache."));
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(cache.join(format!("PluginLoader-{}", r.tag)))?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != owner
        || m.mode() & 0o7777 != 0o755
        || m.len() != r.size
    {
        return Err(error("Changed Decky loader."));
    }
    let mut bytes = Vec::new();
    f.take(r.size + 1).read_to_end(&mut bytes)?;
    check_bytes(&bytes, r)
}

fn cache_binary(cache: &Path, owner: u32, r: Release, bytes: &[u8]) -> io::Result<()> {
    trusted_dir(cache, owner, 0o022)?;
    let target = cache.join(format!("PluginLoader-{}", r.tag));
    if absent(&target).is_ok() {
        check_bytes(bytes, r)?;
        let mut temp = tempfile::NamedTempFile::new_in(cache)?;
        temp.write_all(bytes)?;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(target).map_err(|e| e.error)?;
        File::open(cache)?.sync_all()?;
    }
    verify(cache, owner, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, u32) {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("etc/systemd/system")).unwrap();
        fs::create_dir_all(d.path().join("var/lib")).unwrap();
        (d, unsafe { libc::geteuid() })
    }
    fn request(change: Change) -> Request {
        Request {
            account: "player".into(),
            change,
        }
    }

    #[test]
    fn system_manager_must_prove_inactivity_and_exact_origin() {
        let data = format!(
            "LoadState=loaded\nActiveState=inactive\nUnitFileState=disabled\nFragmentPath={FRAGMENT}\nDropInPaths=\nNeedDaemonReload=no\nMainPID=0\nControlPID=0\n"
        );
        validate_manager(true, true, &data).unwrap();
        for (k, v) in [
            ("inactive", "active"),
            ("disabled", "enabled"),
            ("Reload=no", "Reload=yes"),
            ("DropInPaths=", "DropInPaths=foo"),
            ("MainPID=0", "MainPID=20"),
            ("ControlPID=0", ""),
            (FRAGMENT, "/tmp/service"),
        ] {
            assert!(validate_manager(true, true, &data.replace(k, v)).is_err());
        }
        assert!(validate_manager(true, true, &format!("{data}MainPID=0\n")).is_err());
        assert!(validate_manager(false, true, &data).is_err());
        assert!(validate_manager(true, false, &data).is_err());
    }

    #[test]
    fn changed_unit_or_wrong_archive_never_replaces_existing_files() {
        let (dir, owner) = fixture();
        let root = dir.path();
        let unit = root.join("etc/systemd/system").join(UNIT);
        let attempt = |op| request(op).transact(root, owner, 1001, &b"wrong"[..], |_| Ok(()));
        assert!(attempt(Change::Install).is_err());
        assert!(!unit.exists() && !root.join(CACHE).exists());
        fs::write(&unit, b"custom").unwrap();
        for op in [
            Change::Install,
            Change::Update,
            Change::Remove,
            Change::Restore,
            Change::Rollback,
        ] {
            assert!(attempt(op).is_err());
        }
        assert_eq!(fs::read(&unit).unwrap(), b"custom");
        fs::remove_file(&unit).unwrap();
        std::os::unix::fs::symlink(root.join("missing"), &unit).unwrap();
        assert!(attempt(Change::Install).is_err());
        assert!(unit.is_symlink());
    }

    #[test]
    #[ignore = "needs pinned official loaders under TOOLBOX_DECKY_FIXTURES, never runs them"]
    fn decky_system_offline_lifecycle() {
        let (dir, owner) = fixture();
        let root = dir.path();
        let fixtures =
            std::path::PathBuf::from(std::env::var_os("TOOLBOX_DECKY_FIXTURES").unwrap());
        let old = fs::read(fixtures.join("loader-3.3.0")).unwrap();
        let new = fs::read(fixtures.join("loader-3.3.1")).unwrap();
        let unit = root.join("etc/systemd/system").join(UNIT);
        let call = |op, bytes: &[u8]| {
            request(op).transact(root, owner, 1001, bytes, |exists| {
                assert_eq!(exists, unit.exists());
                Ok(())
            })
        };
        call(Change::Install, &old).unwrap();
        let original = fs::read_to_string(&unit).unwrap();
        assert!(original.contains("User=1001\n") && original.contains("NoNewPrivileges=yes"));
        assert!(!original.contains("User=root"));
        assert!(call(Change::Update, &old).is_err());
        let mut checks = 0;
        assert!(
            request(Change::Update)
                .transact(root, owner, 1001, &new[..], |_| {
                    checks += 1;
                    if checks == 2 {
                        Err(error("simulated service start"))
                    } else {
                        Ok(())
                    }
                })
                .is_err()
        );
        assert_eq!(checks, 2);
        assert_eq!(fs::read_to_string(&unit).unwrap(), original);
        call(Change::Update, &new).unwrap();
        assert!(
            fs::read_to_string(&unit)
                .unwrap()
                .contains("PluginLoader-3.3.1")
        );
        call(Change::Rollback, &[]).unwrap();
        assert_eq!(fs::read_to_string(&unit).unwrap(), original);
        call(Change::Remove, &[]).unwrap();
        assert!(!unit.exists());
        assert!(call(Change::Install, &new).is_err());
        call(Change::Restore, &[]).unwrap();
        assert_eq!(fs::read_to_string(&unit).unwrap(), original);
        fs::write(root.join(CACHE).join("PluginLoader-3.3.1"), b"changed").unwrap();
        assert!(call(Change::Update, &new).is_err());
        assert_eq!(fs::read_to_string(&unit).unwrap(), original);
    }
}
