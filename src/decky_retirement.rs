//! Read-only assessment of the official CLI-installed Decky system service.
pub mod boot_link;
pub mod quiesce;
pub mod system;
pub mod user;

use crate::decky_service::{systemctl_at, systemctl_clean_system};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const UNIT: &str = "plugin_loader.service";
const FRAGMENT: &str = "/etc/systemd/system/plugin_loader.service";
const FIELDS: &str = "--property=LoadState,ActiveState,SubState,UnitFileState,FragmentPath,DropInPaths,NeedDaemonReload,User,MainPID,ControlPID,ExecCondition,ExecStart,ExecStartPre,ExecStartPost,ExecReload,ExecStop,ExecStopPost";
const MAX_BYTES: usize = 4096;
const SYSTEM_DIR: &str = "/etc/systemd/system";
const RETIRED: &str = ".steamos-toolbox-decky-retired";
const QUERY: &[&str] = &[
    "--no-pager",
    "--no-ask-password",
    "show",
    "--all",
    FIELDS,
    UNIT,
];

#[derive(Debug, PartialEq, Eq)]
enum Assessment {
    Unknown,
    Absent,
    Mismatch,
    NeedsStop,
    NeedsDisable,
    Ready,
}

fn expected_template(home: &str, log: &str) -> String {
    // Match the serialized CLI installer variants rather than evaluate any
    // systemd command, shell expansion, executable path or hook.
    let base = format!("{home}/homebrew");
    [
        "[Unit]".into(),
        "Description=SteamDeck Plugin Loader".into(),
        "After=network.target".into(),
        "[Service]".into(),
        "Type=simple".into(),
        "User=root".into(),
        "Restart=always".into(),
        "KillMode=process".into(),
        "TimeoutStopSec=15".into(),
        format!("ExecStart={base}/services/PluginLoader"),
        format!("WorkingDirectory={base}/services"),
        format!("Environment=UNPRIVILEGED_PATH={base}"),
        format!("Environment=PRIVILEGED_PATH={base}"),
        format!("Environment=LOG_LEVEL={log}"),
        "[Install]".into(),
        "WantedBy=multi-user.target".into(),
        String::new(),
    ]
    .join("\n")
}

fn recognizes(home: &Path, content: &str) -> bool {
    home.to_str().is_some_and(|p| {
        valid_home(p)
            && ["INFO", "DEBUG"]
                .into_iter()
                .any(|level| content == expected_template(p, level))
    })
}

fn assess(
    ok: bool,
    out: &str,
    home: &Path,
    read_fragment: impl FnOnce() -> io::Result<String>,
) -> Assessment {
    let mut fields = BTreeMap::new();
    for line in out.lines() {
        let Some((key, value)) = line.split_once('=') else {
            return Assessment::Unknown;
        };
        if fields.insert(key, value).is_some() {
            return Assessment::Unknown;
        }
    }
    let has = |k, val| fields.get(k).is_some_and(|value| *value == val);
    if [
        ("LoadState", "not-found"),
        ("ActiveState", "inactive"),
        ("FragmentPath", ""),
        ("UnitFileState", ""),
        ("DropInPaths", ""),
        ("NeedDaemonReload", "no"),
    ]
    .into_iter()
    .all(|(k, v)| has(k, v))
    {
        return Assessment::Absent;
    }
    if !ok || !has("LoadState", "loaded") {
        return Assessment::Unknown;
    }
    if has("NeedDaemonReload", "yes")
        || !has("FragmentPath", FRAGMENT)
        || !has("DropInPaths", "")
        || !has("NeedDaemonReload", "no")
        || !has("User", "root")
        || ![
            "ExecCondition",
            "ExecStartPre",
            "ExecStartPost",
            "ExecReload",
            "ExecStop",
            "ExecStopPost",
        ]
        .into_iter()
        // systemd's custom Exec* printer only emits rows for configured
        // commands, even with --all (including systemd v249). Require the
        // expected ExecStart record as positive evidence of that printer.
        .all(|k| fields.get(k).is_none_or(|value| value.is_empty()))
    {
        return Assessment::Mismatch;
    }
    let Ok(unit) = read_fragment() else {
        return Assessment::Mismatch;
    };
    let Some(home_path) = home.to_str().filter(|p| valid_home(p)) else {
        return Assessment::Mismatch;
    };
    let loader = format!("{home_path}/homebrew/services/PluginLoader");
    let start_prefix = format!("{{ path={loader} ; argv[]={loader} ; ");
    if !recognizes(home, &unit)
        || !fields
            .get("ExecStart")
            .is_some_and(|value| value.starts_with(&start_prefix))
    {
        return Assessment::Mismatch;
    }
    if ![
        ("ActiveState", "inactive"),
        ("SubState", "dead"),
        ("MainPID", "0"),
        ("ControlPID", "0"),
    ]
    .into_iter()
    .all(|(k, v)| has(k, v))
    {
        return Assessment::NeedsStop;
    }
    if !has("UnitFileState", "disabled") {
        return if has("UnitFileState", "enabled") || has("UnitFileState", "enabled-runtime") {
            Assessment::NeedsDisable
        } else {
            Assessment::Unknown
        };
    }
    Assessment::Ready
}

fn read_fragment() -> io::Result<String> {
    let bad = || io::Error::other("Unsafe legacy unit file.");
    for dir in ["/etc", "/etc/systemd", "/etc/systemd/system"] {
        let m = fs::symlink_metadata(dir)?;
        if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 {
            return Err(bad());
        }
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(FRAGMENT)?;
    let m = file.metadata()?;
    if !m.is_file() || m.uid() != 0 || m.nlink() != 1 || m.mode() & 0o022 != 0 {
        return Err(bad());
    }
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(bad());
    }
    String::from_utf8(bytes).map_err(io::Error::other)
}

/// Explicitly selected normal local account; no arbitrary file path and no
/// inference from the calling root process or SUDO environment variables.
#[derive(Debug)]
pub struct ParkOperation(String);

impl ParkOperation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        let [action, owner] = args else {
            return Err("Expected decky-legacy park ACCOUNT.");
        };
        if action != "park" || !valid_account(owner) {
            return Err("Expected decky-legacy park ACCOUNT with an ordinary local account name.");
        }
        Ok(Self(owner.clone()))
    }

    pub fn describe(&self) -> String {
        format!(
            "Park the exact official-style Decky system unit for {} only if already stopped and disabled. Keep its bytes, do not start, stop, enable or reload anything. Reboot later to refresh systemd.",
            self.0
        )
    }

    pub fn apply(&self) -> io::Result<PathBuf> {
        let uid = unsafe { libc::geteuid() };
        if uid != 0 {
            return Err(io::Error::other("Administrator privileges required."));
        }
        // Do not consult HOME, environment-selected NSS databases, or user files.
        trusted_dir(Path::new("/etc"), 0, 0o022)?;
        trusted_dir(Path::new("/etc/systemd"), 0, 0o022)?;
        let text = read_file(Path::new("/etc/passwd"), 0, 1024 * 1024)?.0;
        let home = local_home(&text, &self.0).ok_or_else(|| {
            io::Error::other(
                "No unambiguous ordinary local account with a supported home was found.",
            )
        })?;
        let area = trusted_dir(Path::new(SYSTEM_DIR), 0, 0o022)?;
        if unsafe { libc::flock(area.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::other(
                "A Toolbox service-file transaction is already active.",
            ));
        }
        park_in(&area, 0, &home, || systemctl_clean_system(QUERY))?;
        Ok(Path::new(SYSTEM_DIR).join(RETIRED).join(UNIT))
    }
}

fn valid_account(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

fn valid_home(s: &str) -> bool {
    s.len() < 512
        && s.starts_with('/')
        && s != "/"
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
        && s[1..]
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn local_home(passwd: &str, name: &str) -> Option<PathBuf> {
    let mut matching = passwd.lines().filter_map(|line| {
        let fields: Vec<_> = line.split(':').collect();
        (fields.first().copied() == Some(name)).then_some(fields)
    });
    let row = matching.next()?;
    if matching.next().is_some()
        || row.len() != 7
        || !(1000..65534).contains(&row[2].parse::<u32>().ok()?)
        || !valid_home(row[5])
    {
        return None;
    }
    Some(PathBuf::from(row[5]))
}

fn trusted_dir(p: &Path, owner: u32, mask: u32) -> io::Result<File> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(p)?;
    let m = dir.metadata()?;
    if m.uid() != owner || m.mode() & mask != 0 {
        return Err(io::Error::other("Unsafe systemd directory permissions."));
    }
    Ok(dir)
}

fn read_file(p: &Path, owner: u32, limit: usize) -> io::Result<(String, (u64, u64))> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(p)?;
    let m = file.metadata()?;
    let bad = || io::Error::other("Unsafe or changed system configuration file.");
    if !m.is_file()
        || m.uid() != owner
        || m.nlink() != 1
        || m.mode() & 0o022 != 0
        || m.len() > limit as u64
    {
        return Err(bad());
    }
    let mut bytes = Vec::new();
    (&file).take((limit + 1) as u64).read_to_end(&mut bytes)?;
    let after = file.metadata()?;
    if m.len() != bytes.len() as u64
        || m.len() != after.len()
        || (m.ctime(), m.ctime_nsec(), m.mtime(), m.mtime_nsec())
            != (
                after.ctime(),
                after.ctime_nsec(),
                after.mtime(),
                after.mtime_nsec(),
            )
    {
        return Err(bad());
    }
    Ok((
        String::from_utf8(bytes).map_err(io::Error::other)?,
        (m.dev(), m.ino()),
    ))
}

fn fd_path(f: &File) -> PathBuf {
    Path::new("/proc/self/fd").join(f.as_raw_fd().to_string())
}

fn park_in(
    area: &File,
    owner: u32,
    home: &Path,
    mut manager: impl FnMut() -> io::Result<(bool, String)>,
) -> io::Result<()> {
    let base = fd_path(area);
    let active = base.join(UNIT);
    let original = read_file(&active, owner, MAX_BYTES)?;
    let verify = |(ok, out): (bool, String)| -> io::Result<()> {
        if assess(ok, &out, home, || Ok(original.0.clone())) != Assessment::Ready
            || read_file(&active, owner, MAX_BYTES)? != original
        {
            return Err(io::Error::other(
                "No change: expected the exact official unit, stopped and disabled with no hooks or overrides.",
            ));
        }
        Ok(())
    };
    verify(manager()?)?;
    let retired = base.join(RETIRED);
    match fs::DirBuilder::new().mode(0o700).create(&retired) {
        Ok(()) => area.sync_all()?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let store = trusted_dir(&retired, owner, 0o077)?;
    if store.metadata()?.dev() != area.metadata()?.dev() {
        return Err(io::Error::other(
            "The recovery directory is not on the unit filesystem.",
        ));
    }
    let destination = fd_path(&store).join(UNIT);
    verify(manager()?)?;
    crate::safe_fs::rename_new(&active, &destination)?;
    if let Err(error) = (|| {
        if read_file(&destination, owner, MAX_BYTES)? != original {
            return Err(io::Error::other(
                "The parked file no longer matches the verified input.",
            ));
        }
        store.sync_all()?;
        area.sync_all()
    })() {
        return Err(io::Error::other(format!(
            "The unit was moved to the protected recovery folder but verification or sync failed: {error}. No service commands ran."
        )));
    }
    Ok(())
}

pub fn report(en: bool) -> String {
    let status = (|| {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from)?;
        if !home.is_absolute() {
            return None;
        }
        let home = home.canonicalize().ok()?;
        let uid = unsafe { libc::geteuid() };
        let m = home.metadata().ok()?;
        if uid == 0 || m.uid() != uid || m.mode() & 0o022 != 0 {
            return None;
        }
        let (ok, out) = systemctl_at(
            "/usr/bin/systemctl",
            false,
            &[
                "--no-pager",
                "--no-ask-password",
                "show",
                "--all",
                FIELDS,
                UNIT,
            ],
        )
        .ok()?;
        Some(assess(ok, &out, &home, read_fragment))
    })()
    .unwrap_or(Assessment::Unknown);
    let (zh, english) = match status {
        Assessment::Unknown => (
            "无法确认旧 Decky 系统服务状态。",
            "Legacy Decky system unit state is unknown.",
        ),
        Assessment::Absent => (
            "系统管理器未发现旧 Decky 系统服务。",
            "The system manager reports no legacy Decky system unit.",
        ),
        Assessment::Mismatch => (
            "旧服务与官方安装模板不一致，或有未应用的更改。不要用此流程移动它。",
            "The registered unit does not match the supported installer template or has pending changes. Do not use this migration path.",
        ),
        Assessment::NeedsStop => (
            "识别到旧官方样式的系统服务，但未确认已完全停止。",
            "The official-style system unit is present but not proven fully stopped.",
        ),
        Assessment::NeedsDisable => (
            "旧系统服务已停止，但仍启用开机启动。",
            "The legacy system unit is stopped but still enabled.",
        ),
        Assessment::Ready => (
            "已识别官方样式、已停止且已禁用的旧系统服务，可继续规划退役。",
            "Recognized the stopped and disabled official-style legacy unit. Ready for retirement planning.",
        ),
    };
    let (detail, notice) = if en {
        (
            english,
            "Read only. No service was changed, no hook was run, and no loader authenticity or other user unit was verified.",
        )
    } else {
        (
            zh,
            "仅检查；未修改服务、未运行钩子，也未核验二进制来源或其他用户服务。",
        )
    };
    format!("{detail}\n{notice}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn systemd_fixture() -> String {
        format!(
            "LoadState=loaded\nActiveState=inactive\nSubState=dead\nUnitFileState=disabled\nFragmentPath={FRAGMENT}\nDropInPaths=\nNeedDaemonReload=no\nUser=root\nMainPID=0\nControlPID=0\nExecStart={{ path=/home/alex/homebrew/services/PluginLoader ; argv[]=/home/alex/homebrew/services/PluginLoader ; ignore_errors=no }}\nExecCondition=\nExecStartPre=\nExecStartPost=\nExecReload=\nExecStop=\nExecStopPost=\n"
        )
    }

    #[test]
    fn verifies_supported_templates_and_refuses_hooks_stale_units_and_different_home() {
        let home = Path::new("/home/alex");
        let bytes = expected_template("/home/alex", "INFO");
        let state = systemd_fixture();
        let run = |out: &str, content: &str| assess(true, out, home, || Ok(content.to_owned()));
        assert_eq!(run(&state, &bytes), Assessment::Ready);
        let v249 = state
            .lines()
            .filter(|l| !(l.starts_with("Exec") && l.ends_with('=')))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(run(&v249, &bytes), Assessment::Ready);
        assert_eq!(
            run(
                &(v249 + "\nExecStop={ path=/bin/false ; argv[]=/bin/false }"),
                &bytes
            ),
            Assessment::Mismatch
        );
        assert_eq!(
            run(&state, &expected_template("/home/alex", "DEBUG")),
            Assessment::Ready
        );
        for update in [
            state.replace("ExecStop=\n", "ExecStop={ arguments }\n"),
            state.replace("DropInPaths=\n", "DropInPaths=/etc/overrides.conf\n"),
            state.replace("NeedDaemonReload=no", "NeedDaemonReload=yes"),
            state.replace(FRAGMENT, "/usr/lib/systemd/system/plugin_loader.service"),
            state
                .lines()
                .filter(|l| !l.starts_with("ExecStart="))
                .collect::<Vec<_>>()
                .join("\n"),
            state.replace(
                "argv[]=/home/alex/homebrew/services/PluginLoader",
                "argv[]=/usr/bin/false",
            ),
        ] {
            assert_eq!(run(&update, &bytes), Assessment::Mismatch);
        }
        assert_eq!(
            run(&state, &expected_template("/home/other", "INFO")),
            Assessment::Mismatch
        );
        assert_eq!(
            run(&state, &bytes.replace("User=root", "User=alex")),
            Assessment::Mismatch
        );
        assert_eq!(
            run(&state.replace("MainPID=0", "MainPID=123"), &bytes),
            Assessment::NeedsStop
        );
        assert_eq!(
            run(
                &state.replace("UnitFileState=disabled", "UnitFileState=enabled"),
                &bytes
            ),
            Assessment::NeedsDisable
        );
        assert_eq!(run(&(state + "MainPID=12\n"), &bytes), Assessment::Unknown);
    }

    #[test]
    fn park_moves_only_exact_inactive_file_and_preserves_conflicts() {
        let td = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let dir = trusted_dir(td.path(), uid, 0o022).unwrap();
        let home = Path::new("/home/alex");
        let payload = expected_template("/home/alex", "INFO");
        let active = td.path().join(UNIT);
        let retired = td.path().join(RETIRED);
        let backup = retired.join(UNIT);
        fs::write(&active, &payload).unwrap();
        let state = systemd_fixture();
        let run = |status: &str| park_in(&dir, uid, home, || Ok((true, status.to_owned())));
        let enabled = state.replace("UnitFileState=disabled", "UnitFileState=enabled");
        assert!(run(&enabled).is_err());
        assert!(!retired.exists());
        assert_eq!(fs::read_to_string(&active).unwrap(), payload);
        fs::DirBuilder::new().mode(0o700).create(&retired).unwrap();
        fs::write(&backup, "do not overwrite").unwrap();
        assert!(run(&state).is_err());
        assert_eq!(fs::read_to_string(&active).unwrap(), payload);
        assert_eq!(fs::read_to_string(&backup).unwrap(), "do not overwrite");
        fs::remove_file(&backup).unwrap();
        let changed = || fs::write(&active, format!("{payload}ExecStop=/bin/false\n")).unwrap();
        changed();
        assert!(run(&state).is_err());
        assert!(!backup.exists());
        fs::write(&active, &payload).unwrap();
        let inode = fs::metadata(&active).unwrap().ino();
        let mut n = 0;
        assert!(
            park_in(&dir, uid, home, || {
                n += 1;
                if n == 2 {
                    changed();
                }
                Ok((true, state.clone()))
            })
            .is_err()
        );
        assert!(!backup.exists());
        fs::write(&active, &payload).unwrap();
        run(&state).unwrap();
        assert!(!active.exists());
        assert_eq!(fs::read_to_string(&backup).unwrap(), payload);
        assert_eq!(fs::metadata(&backup).unwrap().ino(), inode);
        assert!(run(&state).is_err());
    }

    #[test]
    fn privileged_owner_comes_only_from_the_explicit_local_account() {
        assert!(valid_account("steamos-user"));
        assert!(
            !valid_account("/tmp/home") && !valid_account("CLONE") && !valid_account("--apply")
        );
        let row = "alex:x:1000:1000:Alex:/home/alex:/bin/bash";
        assert_eq!(
            local_home(row, "alex").as_deref(),
            Some(Path::new("/home/alex"))
        );
        assert!(local_home(row, "other").is_none());
        assert!(local_home(&format!("{row}\n{row}"), "alex").is_none());
        assert!(local_home(&row.replace("1000", "0"), "alex").is_none());
        assert!(local_home(&row.replace("/home/alex", "/home/../alex"), "alex").is_none());
    }

    #[test]
    fn missing_manager_never_counts_as_proven_absence() {
        let home = Path::new("/home/alex");
        assert_eq!(
            assess(false, "", home, || panic!("no read")),
            Assessment::Unknown
        );
        assert_eq!(
            assess(
                false,
                "LoadState=not-found\nActiveState=inactive\nFragmentPath=\nUnitFileState=\nDropInPaths=\nNeedDaemonReload=no\n",
                home,
                || panic!("no read")
            ),
            Assessment::Absent
        );
    }
}
