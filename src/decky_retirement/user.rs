//! Park exactly one disabled user fragment. Never run a loader, start a unit,
//! reload a manager, or use the system-service retirement path.
use super::{MAX_BYTES, UNIT, fd_path, local_home, read_file, trusted_dir, valid_account};
use crate::{decky_service, safe_fs};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

const STORE: &str = ".steamos-toolbox-decky-user";
const PROPS: &str = "--property=Id,Names,LoadState,ActiveState,SubState,MainPID,ControlPID,UnitFileState,FragmentPath,NeedDaemonReload,DropInPaths,TriggeredBy,RequiredBy,WantedBy,UpheldBy,BoundBy,ExecStart,ExecStartPre,ExecStartPost,ExecCondition,ExecStop,ExecStopPost,ExecReload";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Change {
    Park,
    Restore,
}

fn bad() -> io::Error {
    io::Error::other(
        "Unsupported, unsafe or changed legacy Decky user unit. Check the user service and its archive.",
    )
}

fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(bad()),
    }
}

struct User {
    home: PathBuf,
    name: String,
    uid: u32,
}

impl User {
    fn current() -> io::Result<Self> {
        let uid = unsafe { libc::geteuid() };
        if !(1000..65534).contains(&uid)
            || uid != unsafe { libc::getuid() }
            || env::consts::ARCH != "x86_64"
            || crate::system::inspect().host_os != crate::system::HostOs::SteamOs
        {
            return Err(io::Error::other(
                "Use an ordinary local x86_64 SteamOS account.",
            ));
        }
        let passwd = read_file(Path::new("/etc/passwd"), 0, 1024 * 1024)?.0;
        let mut names = passwd
            .lines()
            .filter(|l| l.split(':').nth(2).and_then(|v| v.parse::<u32>().ok()) == Some(uid))
            .filter_map(|l| l.split(':').next());
        let name = names.next().filter(|s| valid_account(s)).ok_or_else(bad)?;
        let home = local_home(&passwd, name).ok_or_else(bad)?;
        if names.next().is_some()
            || env::var_os("HOME").as_deref() != Some(home.as_os_str())
            || env::var_os("XDG_CONFIG_HOME")
                .is_some_and(|x| !x.is_empty() && x != home.join(".config").as_os_str())
        {
            return Err(bad());
        }
        Ok(Self {
            home,
            name: name.into(),
            uid,
        })
    }

    fn root(&self) -> PathBuf {
        self.home.join(".config/systemd/user")
    }

    fn open(&self) -> io::Result<File> {
        let mut dir = trusted_dir(&self.home, self.uid, 0o022)?;
        for name in [".config", "systemd", "user"] {
            dir = trusted_dir(&fd_path(&dir).join(name), self.uid, 0o022)?;
        }
        Ok(dir)
    }

    fn loader(&self) -> String {
        self.home
            .join("homebrew/services/PluginLoader")
            .display()
            .to_string()
    }

    // The old uninstaller removed this user path, but the upstream installer
    // writes a system unit. Recognize a narrow compatible shape, not provenance.
    fn compatible(&self, text: &str) -> bool {
        let base = self.home.join("homebrew").display().to_string();
        let mut section = "";
        let mut fields = BTreeMap::new();
        for line in text.lines() {
            if line.ends_with('\\') || line.contains('\0') {
                return false;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if matches!(
                (section, line),
                ("", "[Unit]") | ("[Unit]", "[Service]") | ("[Service]", "[Install]")
            ) {
                section = line;
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return false;
            };
            let ok = match (section, key) {
                ("[Unit]", "Description") => {
                    matches!(value, "SteamDeck Plugin Loader" | "Decky Loader")
                }
                ("[Unit]", "After" | "Wants") => {
                    matches!(value, "network.target" | "network-online.target")
                }
                ("[Service]", "Type") => value == "simple",
                ("[Service]", "User") => value == self.name,
                ("[Service]", "ExecStart") => {
                    value == self.loader() || value == "%h/homebrew/services/PluginLoader"
                }
                ("[Service]", "WorkingDirectory") => {
                    value == base
                        || value == format!("{base}/services")
                        || matches!(value, "%h/homebrew" | "%h/homebrew/services")
                }
                ("[Service]", "Restart") => matches!(value, "always" | "on-failure"),
                ("[Service]", "RestartSec") => value == "3",
                ("[Service]", "TimeoutStopSec") => value == "15",
                ("[Service]", "KillMode") => value == "process",
                ("[Service]", "NoNewPrivileges") => value == "yes",
                ("[Service]", "Environment") => {
                    let pair = value
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .unwrap_or(value);
                    let Some((var, path)) = pair.split_once('=') else {
                        return false;
                    };
                    if !matches!(
                        var,
                        "HOMEBREW_FOLDER" | "UNPRIVILEGED_PATH" | "PRIVILEGED_PATH"
                    ) || (path != base && path != "%h/homebrew")
                        || fields.insert((section, var), path).is_some()
                    {
                        return false;
                    }
                    continue;
                }
                ("[Install]", "WantedBy") => {
                    matches!(value, "default.target" | "multi-user.target")
                }
                _ => false,
            };
            if !ok || fields.insert((section, key), value).is_some() {
                return false;
            }
        }
        [
            ("[Unit]", "Description"),
            ("[Service]", "ExecStart"),
            ("[Install]", "WantedBy"),
        ]
        .iter()
        .all(|k| fields.contains_key(k))
    }

    fn checked(&self, path: &Path) -> io::Result<String> {
        let m = fs::symlink_metadata(path)?;
        let mode = m.mode() & 0o7777;
        if !m.is_file() || !matches!(mode, 0o600 | 0o644 | 0o640) {
            return Err(bad());
        }
        let (text, id) = read_file(path, self.uid, MAX_BYTES)?;
        if id != (m.dev(), m.ino()) || !self.compatible(&text) {
            return Err(bad());
        }
        Ok(format!(
            "{}-{mode:o}-{:x}.parked",
            m.ino(),
            Sha256::digest(text.as_bytes())
        ))
    }
}

fn manager_read(user: bool, args: &[&str]) -> io::Result<(bool, String)> {
    decky_service::systemctl_at("/usr/bin/systemctl", user, args)
}

fn guard(
    account: &User,
    op: Change,
    read: impl Fn(bool, &[&str]) -> io::Result<(bool, String)>,
) -> io::Result<()> {
    for (user, unit) in [(false, UNIT), (true, decky_service::UNIT), (true, UNIT)] {
        let (ok, out) = read(
            user,
            &[
                "--no-ask-password",
                "--no-pager",
                "--full",
                "show",
                "--all",
                PROPS,
                unit,
            ],
        )?;
        let mut props = BTreeMap::new();
        for line in out.lines() {
            let (k, v) = line.split_once('=').ok_or_else(bad)?;
            if props.insert(k, v).is_some() {
                return Err(bad());
            }
        }
        let is = |k: &str, v: &str| props.get(k) == Some(&v);
        if !is("ActiveState", "inactive") || !is("NeedDaemonReload", "no") || !is("DropInPaths", "")
        {
            return Err(io::Error::other(
                "Decky state is busy, overridden or stale. Check both service managers.",
            ));
        }
        if !user || unit != UNIT || op == Change::Restore {
            if !is("LoadState", "not-found") || !is("FragmentPath", "") || !is("UnitFileState", "")
            {
                return Err(io::Error::other(
                    "A conflicting Decky registration is present. Refresh the service state before migrating.",
                ));
            }
        } else {
            let loader = account.loader();
            if !ok
                || !is("Id", UNIT)
                || !is("Names", UNIT)
                || !is("LoadState", "loaded")
                || !is("UnitFileState", "disabled")
                || !is("SubState", "dead")
                || !is("MainPID", "0")
                || !is("ControlPID", "0")
                || !is(
                    "FragmentPath",
                    account.root().join(UNIT).to_str().ok_or_else(bad)?,
                )
                || !props.get("ExecStart").is_some_and(|s| {
                    s.starts_with(&format!("{{ path={loader} ; argv[]={loader} ; "))
                })
            {
                return Err(io::Error::other(
                    "Expected the exact stopped, disabled legacy Decky user service.",
                ));
            }
        }
        if user
            && unit == UNIT
            && (["WantedBy", "RequiredBy", "TriggeredBy"]
                .iter()
                .any(|k| !is(k, ""))
                || [
                    "BoundBy",
                    "UpheldBy",
                    "ExecStartPre",
                    "ExecStartPost",
                    "ExecStop",
                    "ExecStopPost",
                    "ExecReload",
                    "ExecCondition",
                ]
                .iter()
                .any(|k| props.get(k).is_some_and(|v| !v.is_empty())))
        {
            return Err(bad());
        }
    }
    for user in [false, true] {
        let (ok, jobs) = read(
            user,
            &[
                "--no-pager",
                "--no-ask-password",
                "--plain",
                "--full",
                "--no-legend",
                "list-jobs",
            ],
        )?;
        if !ok
            || jobs
                .split_ascii_whitespace()
                .any(|s| s == UNIT || s == decky_service::UNIT)
        {
            return Err(io::Error::other("Cannot rule out queued Decky jobs."));
        }
    }
    Ok(())
}

/// Explicit CLI inspection. Do not scan personal units in the background.
pub fn inspect(en: bool) -> String {
    let check = || -> io::Result<Change> {
        let user = User::current()?;
        let dir = user.open()?;
        let root = fd_path(&dir);
        check_links(&root)?;
        let active = root.join(UNIT);
        let archive = root.join(STORE);
        let op = match fs::symlink_metadata(&active) {
            Ok(_) => {
                user.checked(&active)?;
                match trusted_dir(&archive, user.uid, 0o077) {
                    Ok(dir) if fs::read_dir(fd_path(&dir))?.next().is_none() => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    _ => return Err(bad()),
                }
                Change::Park
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let dir = trusted_dir(&archive, user.uid, 0o077)?;
                let mut files = fs::read_dir(fd_path(&dir))?;
                let source = files.next().ok_or_else(bad)??.path();
                if files.next().is_some() || source != fd_path(&dir).join(user.checked(&source)?) {
                    return Err(bad());
                }
                Change::Restore
            }
            Err(e) => return Err(e),
        };
        guard(&user, op, manager_read)?;
        Ok(op)
    };
    match (check(), en) {
        (Ok(Change::Park), true) => {
            "Read only. Disabled legacy Decky user unit is eligible for decky-user-park.".into()
        }
        (Ok(Change::Restore), true) => {
            "Read only. A parked Decky user unit is eligible for decky-user-restore.".into()
        }
        (Ok(Change::Park), false) => {
            "只读检查：已禁用的旧 Decky 用户服务可移出（decky-user-park）。".into()
        }
        (Ok(Change::Restore), false) => {
            "只读检查：已移出的旧 Decky 用户服务可恢复（decky-user-restore）。".into()
        }
        (Err(e), true) => format!("Read only. No verified Decky user unit action available. {e}"),
        (Err(e), false) => format!("只读检查：未确认可移出或恢复的 Decky 用户服务。{e}"),
    }
}

fn check_links(root: &Path) -> io::Result<()> {
    absent(&root.join(decky_service::UNIT))?;
    absent(&root.join(format!("{UNIT}.d")))?;
    for entry in fs::read_dir(root)? {
        let e = entry?;
        let name = e.file_name();
        if [".requires", ".wants", ".upholds"]
            .iter()
            .any(|ext| name.as_encoded_bytes().ends_with(ext.as_bytes()))
        {
            if !e.file_type()?.is_dir() {
                return Err(bad());
            }
            absent(&e.path().join(UNIT))?;
        }
        if name.as_encoded_bytes().ends_with(b".service")
            && e.file_type()?.is_symlink()
            && fs::read_link(e.path())?.file_name() == Some(UNIT.as_ref())
        {
            return Err(bad());
        }
    }
    Ok(())
}

impl Change {
    pub fn describe(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Park, true) => {
                "Park only the stopped and disabled legacy Decky user unit in a private directory. No service reload, start or deletion. Refresh the user manager before migration."
            }
            (Self::Restore, true) => {
                "Restore the unchanged legacy Decky user unit as disabled, without overwriting, enabling or starting it. No other Decky service may be registered."
            }
            (Self::Park, false) => {
                "只移出已停止且已禁用的旧 Decky 用户服务文件到私有目录。不删除、不启动、不重载。迁移前请先刷新用户服务状态。"
            }
            (Self::Restore, false) => {
                "原样恢复已移出的旧 Decky 用户服务文件。保持禁用，不覆盖、不启动。发现其他 Decky 服务时拒绝恢复。"
            }
        }
    }

    pub fn apply(self) -> io::Result<PathBuf> {
        let account = User::current()?;
        self.move_unit(&account, || guard(&account, self, manager_read))
    }

    fn move_unit(self, user: &User, check: impl Fn() -> io::Result<()>) -> io::Result<PathBuf> {
        let dir = user.open()?;
        let root = fd_path(&dir);
        let active = root.join(UNIT);
        let archive = root.join(STORE);
        check_links(&root)?;
        match self {
            Self::Park => {
                user.checked(&active)?;
            }
            Self::Restore => {
                absent(&active)?;
                trusted_dir(&archive, user.uid, 0o077)?;
            }
        }
        check()?;
        let _lock = decky_service::migration_lock(&user.home, user.uid)?;
        if self == Self::Park {
            match fs::DirBuilder::new().mode(0o700).create(&archive) {
                Ok(()) => dir.sync_all()?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        let saved = trusted_dir(&archive, user.uid, 0o077)?;
        let store = fd_path(&saved);
        let mut items = fs::read_dir(&store)?;
        let (from, to, key, result) = match self {
            Self::Park => {
                let key = user.checked(&active)?;
                let dest = store.join(&key);
                let result = user.root().join(STORE).join(&key);
                (active, dest, key, result)
            }
            Self::Restore => {
                let source = items.next().ok_or_else(bad)??.path();
                let key = user.checked(&source)?;
                if source != store.join(&key) {
                    return Err(bad());
                }
                (source, active, key, user.root().join(UNIT))
            }
        };
        if items.next().is_some() {
            return Err(bad());
        }
        check()?;
        check_links(&root)?;
        let same = |a: &File, b: &File| -> io::Result<bool> {
            let a = a.metadata()?;
            let b = b.metadata()?;
            Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
        };
        if !same(&dir, &user.open()?)?
            || !same(&saved, &trusted_dir(&archive, user.uid, 0o077)?)?
            || user.checked(&from)? != key
        {
            return Err(bad());
        }
        safe_fs::rename_new(&from, &to)?;
        if saved.sync_all().and_then(|_| dir.sync_all()).is_err()
            || user.checked(&to).ok().as_ref() != Some(&key)
        {
            return Err(io::Error::other(
                "Decky unit moved, but verification or sync failed. Inspect the user unit and its retained archive before retrying.",
            ));
        }
        Ok(result)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn fixture() -> (tempfile::TempDir, User, String) {
        let temp = tempfile::tempdir().unwrap();
        let user = User {
            home: temp.path().into(),
            name: "example".into(),
            uid: unsafe { libc::geteuid() },
        };
        fs::create_dir_all(user.root()).unwrap();
        let text = format!(
            "[Unit]\nDescription=SteamDeck Plugin Loader\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=simple\n# FIX-LEAD: decky service\nUser=example\nEnvironment=\"HOMEBREW_FOLDER={0}/homebrew\"\nEnvironment=\"UNPRIVILEGED_PATH={0}/homebrew\"\nEnvironment=\"PRIVILEGED_PATH={0}/homebrew\"\nWorkingDirectory={0}/homebrew\nExecStart={1}\nRestart=always\nRestartSec=3\n\n[Install]\nWantedBy=multi-user.target\n",
            user.home.display(),
            user.loader()
        );
        fs::write(user.root().join(UNIT), &text).unwrap();
        (temp, user, text)
    }

    fn query(u: &User, op: Change, user: bool, args: &[&str]) -> io::Result<(bool, String)> {
        let name = *args.last().unwrap();
        if name == "list-jobs" {
            return Ok((true, String::new()));
        }
        assert!(args.contains(&"show"));
        let common = "ActiveState=inactive\nNeedDaemonReload=no\nDropInPaths=\nWantedBy=\nRequiredBy=\nTriggeredBy=\n";
        if !user || name != UNIT || op == Change::Restore {
            return Ok((
                false,
                format!("{common}LoadState=not-found\nFragmentPath=\nUnitFileState=\n"),
            ));
        }
        Ok((
            true,
            format!(
                "{common}LoadState=loaded\nId={UNIT}\nNames={UNIT}\nSubState=dead\nMainPID=0\nControlPID=0\nFragmentPath={}\nUnitFileState=disabled\nExecStart={{ path={} ; argv[]={} ; ignore_errors=no }}\n",
                u.root().join(UNIT).display(),
                u.loader(),
                u.loader()
            ),
        ))
    }

    fn run(u: &User, op: Change) -> io::Result<PathBuf> {
        op.move_unit(u, || guard(u, op, |user, args| query(u, op, user, args)))
    }

    pub(crate) fn move_fixture(home: &Path, op: Change) -> io::Result<PathBuf> {
        run(
            &User {
                home: home.into(),
                name: "example".into(),
                uid: unsafe { libc::geteuid() },
            },
            op,
        )
    }

    #[test]
    #[ignore = "needs systemctl with --global --root support; no live manager or service operations"]
    fn offline_systemctl_observes_disabled_then_missing_then_disabled() {
        let (_tmp, u, _) = fixture();
        // Point systemctl's offline user-unit search at the same disposable
        // files without changing the host's global or per-user configuration.
        symlink(".config", u.home.join("etc")).unwrap();
        let observe = || {
            let out = std::process::Command::new("/usr/bin/systemctl")
                .env_clear()
                .env("LC_ALL", "C")
                .arg("--global")
                .arg("--root")
                .arg(&u.home)
                .args(["is-enabled", UNIT])
                .output()
                .unwrap();
            assert!(!out.status.success());
            let text = String::from_utf8(out.stdout).unwrap();
            let error = String::from_utf8(out.stderr).unwrap();
            if text.trim() == "not-found"
                || error.contains("No such file or directory")
                || error.contains("does not exist")
            {
                "not-found"
            } else {
                assert_eq!(text.trim(), "disabled", "{error}");
                "disabled"
            }
        };
        assert_eq!(observe(), "disabled");
        run(&u, Change::Park).unwrap();
        assert_eq!(observe(), "not-found");
        run(&u, Change::Restore).unwrap();
        assert_eq!(observe(), "disabled");
    }

    #[test]
    fn retires_and_restores_only_the_same_disabled_user_fragment() {
        let (_tmp, u, text) = fixture();
        let old = u.root().join(UNIT);
        let inode = fs::metadata(&old).unwrap().ino();
        let plugin = u.home.join("homebrew/plugins/keep");
        fs::create_dir_all(plugin.parent().unwrap()).unwrap();
        fs::write(&plugin, b"untouched").unwrap();
        let saved = run(&u, Change::Park).unwrap();
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(&saved).unwrap(), text);
        assert_eq!(
            fs::metadata(saved.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
        assert!(run(&u, Change::Park).is_err());
        fs::write(&old, b"conflict").unwrap();
        assert!(run(&u, Change::Restore).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"conflict");
        fs::remove_file(&old).unwrap();
        fs::write(&saved, text.replace("RestartSec=3\n", "")).unwrap();
        assert!(run(&u, Change::Restore).is_err());
        fs::write(&saved, &text).unwrap();
        assert_eq!(run(&u, Change::Restore).unwrap(), old);
        assert_eq!(fs::metadata(&old).unwrap().ino(), inode);
        assert_eq!(fs::read_to_string(&old).unwrap(), text);
        assert_eq!(fs::read(&plugin).unwrap(), b"untouched");
        assert!(!saved.exists());
        run(&u, Change::Park).unwrap();
    }

    #[test]
    fn rejects_ambiguous_state_conflicts_and_job_races() {
        use std::cell::Cell;
        let (_tmp, u, _) = fixture();
        for (before, after) in [
            ("inactive", "active"),
            ("disabled", "enabled"),
            ("MainPID=0", "MainPID=19"),
            ("NeedDaemonReload=no", "NeedDaemonReload=yes"),
            ("DropInPaths=", "DropInPaths=/x"),
            ("TriggeredBy=", "TriggeredBy=bad.timer"),
            ("Names=", "Names=alias.service "),
            ("SubState=dead", "SubState=dead\nSubState=dead"),
            ("ExecStart=", "ExecStop=bad\nExecStart="),
            ("not-found", "loaded"),
            ("argv[]=", "argv[]=unexpected "),
            ("RequiredBy=", "RequiredBy=x.service"),
        ] {
            assert!(
                guard(&u, Change::Park, |user, args| {
                    let (ok, s) = query(&u, Change::Park, user, args)?;
                    Ok((ok, s.replace(before, after)))
                })
                .is_err(),
                "{after}"
            );
        }
        let calls = Cell::new(0);
        assert!(
            Change::Park
                .move_unit(&u, || {
                    calls.set(calls.get() + 1);
                    guard(&u, Change::Park, |user, args| {
                        if calls.get() == 2 && user && args.contains(&"list-jobs") {
                            return Ok((true, format!("1 {UNIT} start waiting")));
                        }
                        query(&u, Change::Park, user, args)
                    })
                })
                .is_err()
        );
        assert_eq!(calls.get(), 2);
        assert!(u.root().join(UNIT).exists());
    }

    #[test]
    fn rejects_unexpected_commands_permissions_links_and_drop_ins() {
        let (_tmp, u, text) = fixture();
        let unit = u.root().join(UNIT);
        for changed in [
            text.replace("User=example", "User=root"),
            text.replace("ExecStart=", "ExecStartPre=/tmp/x\nExecStart="),
            text.replace("ExecStart=", "ExecStart=/tmp/x\nExecStart="),
            text.replace("PluginLoader", "PluginLoader --arg"),
            text.replace("User=example", "EnvironmentFile=/tmp/x"),
            text.replace("Restart=always", "Restart=always\\"),
        ] {
            fs::write(&unit, changed).unwrap();
            assert!(run(&u, Change::Park).is_err());
        }
        fs::write(&unit, &text).unwrap();
        fs::set_permissions(&unit, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(run(&u, Change::Park).is_err());
        fs::set_permissions(&unit, fs::Permissions::from_mode(0o644)).unwrap();
        let link = u.home.join("copy");
        fs::hard_link(&unit, &link).unwrap();
        assert!(run(&u, Change::Park).is_err());
        fs::remove_file(link).unwrap();
        let wants = u.root().join("default.target.wants");
        fs::create_dir(&wants).unwrap();
        symlink(&unit, wants.join(UNIT)).unwrap();
        assert!(run(&u, Change::Park).is_err());
        fs::remove_file(wants.join(UNIT)).unwrap();
        let drop_in = u.root().join(format!("{UNIT}.d"));
        fs::create_dir(&drop_in).unwrap();
        assert!(run(&u, Change::Park).is_err());
        fs::remove_dir(drop_in).unwrap();
        symlink(&u.home, u.root().join(STORE)).unwrap();
        assert!(run(&u, Change::Park).is_err());
        assert_eq!(fs::read_to_string(unit).unwrap(), text);
    }
}
