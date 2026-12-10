//! Read-only assessment of the official CLI-installed Decky system service.
use crate::decky_service::systemctl_at;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const UNIT: &str = "plugin_loader.service";
const FRAGMENT: &str = "/etc/systemd/system/plugin_loader.service";
const FIELDS: &str = "--property=LoadState,ActiveState,SubState,UnitFileState,FragmentPath,DropInPaths,NeedDaemonReload,User,MainPID,ControlPID,ExecCondition,ExecStartPre,ExecStartPost,ExecReload,ExecStop,ExecStopPost";
const MAX_BYTES: usize = 4096;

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
        p.len() < 512
            && p.starts_with('/')
            && p != "/"
            && p.bytes()
                .all(|x| x.is_ascii_alphanumeric() || b"/_-.".contains(&x))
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
        .all(|k| has(k, ""))
    {
        return Assessment::Mismatch;
    }
    let Ok(unit) = read_fragment() else {
        return Assessment::Mismatch;
    };
    if !recognizes(home, &unit) {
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
            "LoadState=loaded\nActiveState=inactive\nSubState=dead\nUnitFileState=disabled\nFragmentPath={FRAGMENT}\nDropInPaths=\nNeedDaemonReload=no\nUser=root\nMainPID=0\nControlPID=0\nExecCondition=\nExecStartPre=\nExecStartPost=\nExecReload=\nExecStop=\nExecStopPost=\n"
        )
    }

    #[test]
    fn verifies_supported_templates_and_refuses_hooks_stale_units_and_different_home() {
        let home = Path::new("/home/alex");
        let bytes = expected_template("/home/alex", "INFO");
        let state = systemd_fixture();
        let run = |out: &str, content: &str| assess(true, out, home, || Ok(content.to_owned()));
        assert_eq!(run(&state, &bytes), Assessment::Ready);
        assert_eq!(
            run(&state, &expected_template("/home/alex", "DEBUG")),
            Assessment::Ready
        );
        for update in [
            state.replace("ExecStop=\n", "ExecStop={ arguments }\n"),
            state.replace("DropInPaths=\n", "DropInPaths=/etc/overrides.conf\n"),
            state.replace("NeedDaemonReload=no", "NeedDaemonReload=yes"),
            state.replace(FRAGMENT, "/usr/lib/systemd/system/plugin_loader.service"),
            state.replace("ExecStop=\n", ""),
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
