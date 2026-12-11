//! Stop one exact legacy root service without changing its boot enablement.
use super::{
    Assessment, FIELDS, MAX_BYTES, SYSTEM_DIR, UNIT, assess, fd_path, local_home, read_file,
    systemctl_clean_system, trusted_dir, valid_account,
};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

const SNAPSHOT: &str = ".steamos-toolbox-decky-quiesced";
const CGROUP: &str = "/system.slice/plugin_loader.service";
pub(super) const CGROUP_ROOT: &str = "/sys/fs/cgroup";
pub(super) const EXTRA: &str = "--property=Names,ControlGroup,Job,KillMode,RequiredBy,RequisiteOf,BoundBy,ConsistsOf,PropagatesStopTo,TriggeredBy,OnFailure,OnSuccess,UpheldBy";
const EMPTY: &[&str] = &[
    "RequiredBy",
    "RequisiteOf",
    "BoundBy",
    "ConsistsOf",
    "PropagatesStopTo",
    "TriggeredBy",
    "OnFailure",
    "OnSuccess",
];
const STOP: &[&str] = &[
    "--no-pager",
    "--no-ask-password",
    "--job-mode=fail",
    "stop",
    UNIT,
];

pub struct QuiesceOperation(String);

impl QuiesceOperation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        let [action, owner] = args else {
            return Err("Expected decky-legacy quiesce ACCOUNT.");
        };
        if action != "quiesce" || !valid_account(owner) {
            return Err(
                "Expected decky-legacy quiesce ACCOUNT with an ordinary local account name.",
            );
        }
        Ok(Self(owner.clone()))
    }

    pub fn describe(&self) -> String {
        format!(
            "Save the exact official-style Decky system unit and state for {}, then stop it only if it is running without dependent services or other cgroup processes. Boot enablement, files and user services stay as they are.",
            self.0
        )
    }

    pub fn apply(&self) -> io::Result<PathBuf> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(io::Error::other("Administrator privileges required."));
        }
        trusted_dir(Path::new("/etc"), 0, 0o022)?;
        trusted_dir(Path::new("/etc/systemd"), 0, 0o022)?;
        let passwd = read_file(Path::new("/etc/passwd"), 0, 1024 * 1024)?.0;
        let home = local_home(&passwd, &self.0)
            .ok_or_else(|| io::Error::other("No unambiguous ordinary local account was found."))?;
        let area = trusted_dir(Path::new(SYSTEM_DIR), 0, 0o022)?;
        if unsafe { libc::flock(area.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::other(
                "A Toolbox service-file transaction is already active.",
            ));
        }
        let query = [
            "--no-pager",
            "--no-ask-password",
            "show",
            "--all",
            FIELDS,
            EXTRA,
            UNIT,
        ];
        quiesce_in(
            &area,
            0,
            &home,
            || systemctl_clean_system(&query),
            || {
                let (ok, _) = systemctl_clean_system(STOP)?;
                if !ok {
                    return Err(io::Error::other(
                        "systemd did not confirm a successful stop.",
                    ));
                }
                Ok(())
            },
            |pid| group_matches(Path::new(CGROUP_ROOT), pid),
        )?;
        Ok(Path::new(SYSTEM_DIR).join(SNAPSHOT))
    }
}

pub(super) fn observed_state(out: &str) -> io::Result<(Option<u32>, &str)> {
    let bad = || {
        io::Error::other(
            "Unsafe systemd state: custom dependencies, queued work, or unexpected processes.",
        )
    };
    let mut fields = BTreeMap::new();
    for line in out.lines() {
        let (k, v) = line.split_once('=').ok_or_else(bad)?;
        if fields.insert(k, v).is_some() {
            return Err(bad());
        }
    }
    let get = |name| fields.get(name).copied();
    if !EMPTY.iter().all(|name| get(*name) == Some(""))
        || !matches!(get("UpheldBy"), None | Some(""))
        || get("Names") != Some(UNIT)
        || get("KillMode") != Some("process")
        || !matches!(get("Job"), None | Some("" | "0"))
        || get("ControlPID") != Some("0")
    {
        return Err(bad());
    }
    let enabled = get("UnitFileState")
        .filter(|s| matches!(*s, "enabled" | "disabled"))
        .ok_or_else(bad)?;
    match (
        get("ActiveState"),
        get("SubState"),
        get("MainPID"),
        get("ControlGroup"),
    ) {
        (Some("active"), Some("running"), Some(pid), Some(CGROUP)) => {
            let pid = pid.parse::<u32>().ok().filter(|p| *p > 1).ok_or_else(bad)?;
            Ok((Some(pid), enabled))
        }
        (Some("inactive"), Some("dead"), Some("0"), None | Some("" | CGROUP)) => {
            Ok((None, enabled))
        }
        _ => Err(bad()),
    }
}

/// Scope a stop to the main process. The exact old unit uses KillMode=process;
/// do not leave running plugins behind or broaden it to kill other processes.
pub(super) fn group_matches(root: &Path, pid: Option<u32>) -> io::Result<()> {
    let bad = || io::Error::other("Legacy service cgroup cannot be verified as isolated.");
    let root = trusted_dir(root, 0, 0o022)?;
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(root.as_raw_fd(), fs.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { fs.assume_init() }.f_type != libc::CGROUP2_SUPER_MAGIC {
        return Err(bad());
    }

    let slice = trusted_dir(&fd_path(&root).join("system.slice"), 0, 0o022)?;
    let group = match trusted_dir(&fd_path(&slice).join(UNIT), 0, 0o022) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound && pid.is_none() => return Ok(()),
        Err(e) => return Err(e),
    };
    let dir = fd_path(&group);
    for (i, entry) in fs::read_dir(&dir)?.enumerate() {
        if i >= 256 || entry?.file_type()?.is_dir() {
            return Err(bad());
        }
    }
    // cgroup virtual files report zero size even when their read has data.
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(dir.join("cgroup.procs"))?;
    use std::io::Read;
    let mut value = String::new();
    f.take(4097).read_to_string(&mut value)?;
    if value.len() > 4096 {
        return Err(bad());
    }
    let mut pids = value.split_ascii_whitespace();
    let first = pids.next();
    if first.map(str::parse::<u32>).transpose().ok() != Some(pid) || pids.next().is_some() {
        return Err(io::Error::other(
            "Stop refused: the legacy service still has child processes or its PID changed.",
        ));
    }
    Ok(())
}

pub(super) fn backup_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn quiesce_in(
    area: &File,
    owner: u32,
    home: &Path,
    mut query: impl FnMut() -> io::Result<(bool, String)>,
    stop: impl FnOnce() -> io::Result<()>,
    group: impl Fn(Option<u32>) -> io::Result<()>,
) -> io::Result<()> {
    let base = fd_path(area);
    let active = base.join(UNIT);
    let original = read_file(&active, owner, MAX_BYTES)?;
    let verify = |(ok, out): (bool, String)| -> io::Result<(Option<u32>, String, String)> {
        if !matches!(
            assess(ok, &out, home, || Ok(original.0.clone())),
            Assessment::NeedsStop | Assessment::NeedsDisable | Assessment::Ready
        ) || read_file(&active, owner, MAX_BYTES)? != original
        {
            return Err(io::Error::other(
                "No stop requested: the exact official-style unit could not be verified.",
            ));
        }
        let (pid, enabled) = observed_state(&out)?;
        Ok((pid, enabled.to_owned(), out))
    };
    let (pid, enabled, before) = verify(query()?)?;
    let pid =
        pid.ok_or_else(|| io::Error::other("Nothing to stop: the loader is already inactive."))?;
    group(Some(pid))?;
    let tmp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&base)?;
    backup_file(&tmp.path().join(UNIT), original.0.as_bytes())?;
    backup_file(&tmp.path().join("before.state"), before.as_bytes())?;
    File::open(tmp.path())?.sync_all()?;
    crate::safe_fs::rename_new(tmp.path(), &base.join(SNAPSHOT))?;
    let _ = tmp.keep();
    area.sync_all()?;
    let (again, again_enabled, _) = verify(query()?)?;
    if again != Some(pid) || again_enabled != enabled {
        return Err(io::Error::other(
            "Stop not requested: systemd state changed after the backup.",
        ));
    }
    group(Some(pid))?;
    let checked = (|| {
        stop()?;
        let (after_pid, after_enabled, _) = verify(query()?)?;
        if after_pid.is_some() || after_enabled != enabled {
            return Err(io::Error::other(
                "The service did not reach inactive/dead with unchanged boot enablement.",
            ));
        }
        group(None)
    })();
    checked.map_err(|e| io::Error::other(format!(
        "Stop was requested but fulfillment could not be verified: {e}. Inspect the service; backup retained at {SYSTEM_DIR}/{SNAPSHOT}."
    )))
}

#[cfg(test)]
mod tests {
    use super::super::{FRAGMENT, expected_template};
    use super::*;
    use std::cell::{Cell, RefCell};

    fn state(active: bool) -> String {
        let mut out = format!(
            "LoadState=loaded\nActiveState={}\nSubState={}\nUnitFileState=enabled\nFragmentPath={FRAGMENT}\nDropInPaths=\nNeedDaemonReload=no\nUser=root\nMainPID={}\nControlPID=0\nExecStart={{ path=/home/alex/homebrew/services/PluginLoader ; argv[]=/home/alex/homebrew/services/PluginLoader ; ignore_errors=no }}\nNames={UNIT}\nKillMode=process\nControlGroup={}\n",
            if active { "active" } else { "inactive" },
            if active { "running" } else { "dead" },
            if active { "200" } else { "0" },
            if active { CGROUP } else { "" },
        );
        for field in EMPTY {
            out.push_str(&format!("{field}=\n"));
        }
        out
    }

    #[test]
    fn quiesce_saves_proof_before_stopping_only_the_verified_process() {
        let where_ = tempfile::tempdir().unwrap();
        let root = where_.path();
        let owner = unsafe { libc::geteuid() };
        let area = trusted_dir(root, owner, 0o022).unwrap();
        let home = Path::new("/home/alex");
        let data = expected_template("/home/alex", "INFO");
        fs::write(root.join(UNIT), &data).unwrap();
        let live = Cell::new(true);
        let inspected = RefCell::new(Vec::new());
        quiesce_in(
            &area,
            owner,
            home,
            || Ok((true, state(live.get()))),
            || {
                assert_eq!(
                    fs::read_to_string(root.join(SNAPSHOT).join(UNIT)).unwrap(),
                    data
                );
                assert_eq!(
                    fs::read_to_string(root.join(SNAPSHOT).join("before.state")).unwrap(),
                    state(true)
                );
                live.set(false);
                Ok(())
            },
            |pid| {
                inspected.borrow_mut().push(pid);
                Ok(())
            },
        )
        .unwrap();
        assert!(!live.get());
        assert_eq!(*inspected.borrow(), [Some(200), Some(200), None]);
        assert_eq!(fs::read_to_string(root.join(UNIT)).unwrap(), data);
    }

    #[test]
    fn quiesce_refuses_dependencies_children_and_changed_pid_without_stopping() {
        let where_ = tempfile::tempdir().unwrap();
        let owner = unsafe { libc::geteuid() };
        let area = trusted_dir(where_.path(), owner, 0o022).unwrap();
        let home = Path::new("/home/alex");
        fs::write(
            where_.path().join(UNIT),
            expected_template("/home/alex", "INFO"),
        )
        .unwrap();
        for report in [
            state(true).replace("ConsistsOf=\n", "ConsistsOf=another.service\n"),
            state(true).replace("TriggeredBy=\n", "TriggeredBy=another.timer\n"),
            state(true).replace(
                "Names=plugin_loader.service",
                "Names=plugin_loader.service alias.service",
            ),
            state(true).replace("OnSuccess=\n", "OnSuccess=another.service\n"),
            state(true).replace("PropagatesStopTo=\n", ""),
            state(true) + "Job=99\n",
        ] {
            assert!(
                quiesce_in(
                    &area,
                    owner,
                    home,
                    || Ok((true, report.clone())),
                    || panic!("stop"),
                    |_| Ok(())
                )
                .is_err()
            );
            assert!(!where_.path().join(SNAPSHOT).exists());
        }
        assert!(
            quiesce_in(
                &area,
                owner,
                home,
                || Ok((true, state(true))),
                || panic!("stop"),
                |_| Err(io::Error::other("extra plugin process"))
            )
            .is_err()
        );
        assert!(!where_.path().join(SNAPSHOT).exists());
        let reads = Cell::new(0);
        assert!(
            quiesce_in(
                &area,
                owner,
                home,
                || {
                    reads.set(reads.get() + 1);
                    Ok((
                        true,
                        if reads.get() == 1 {
                            state(true)
                        } else {
                            state(true).replace("MainPID=200", "MainPID=201")
                        },
                    ))
                },
                || panic!("stop"),
                |_| Ok(())
            )
            .is_err()
        );
        assert_eq!(
            fs::read_to_string(where_.path().join(SNAPSHOT).join("before.state")).unwrap(),
            state(true)
        );
    }
}
