//! Bounded GUI activity. Never store raw targets, plans, subprocess output or error messages.
use super::Toolbox;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Read},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::SystemTime,
};

const LIMIT: usize = 50;
#[derive(Serialize, Deserialize)]
pub(super) struct Entry {
    op: String,
    at: u64,
    system: bool,
    success: bool,
    cancel_requested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    issue: Option<Issue>,
}

fn directory() -> io::Result<PathBuf> {
    env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/state"))
        })
        .map(|p| p.join("steamos-toolbox"))
        .ok_or_else(|| io::Error::other("Missing state directory"))
}

fn read(dir: &Path) -> io::Result<Vec<Entry>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("activity.json"))
    {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        other => other?,
    };
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.len() > 32768
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o077 != 0
    {
        return Err(io::Error::other("Unexpected history file"));
    }
    let rows: Vec<Entry> = serde_json::from_reader(file.take(32769))?;
    if rows.len() > LIMIT
        || rows.iter().any(|r| {
            r.op.is_empty()
                || r.op.len() > 96
                || !r
                    .op
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
    {
        return Err(io::Error::other("Invalid history"));
    }
    Ok(rows)
}

pub(super) fn load() -> io::Result<Vec<Entry>> {
    read(&directory()?)
}

fn append(dir: &Path, entry: Entry) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let guard = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let meta = guard.metadata()?;
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other("Unexpected state directory"));
    }
    guard.try_lock().map_err(io::Error::other)?;
    let mut entries = read(dir)?;
    entries.insert(0, entry);
    entries.truncate(LIMIT);
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut stage, &entries)?;
    stage
        .persist(dir.join("activity.json"))
        .map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn record(
    op: String,
    system: bool,
    success: bool,
    cancel_requested: bool,
    elapsed_ms: u64,
    issue: Option<Issue>,
) -> io::Result<()> {
    append(
        &directory()?,
        Entry {
            op,
            system,
            success,
            cancel_requested,
            elapsed_ms: Some(elapsed_ms),
            issue,
            at: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        },
    )
}

fn time(at: u64) -> String {
    let Ok(seconds) = libc::time_t::try_from(at) else {
        return "?".into();
    };
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r writes a complete tm on success and retains no pointers.
    let t = unsafe {
        if libc::localtime_r(&seconds, local.as_mut_ptr()).is_null() {
            return "?".into();
        }
        local.assume_init()
    };
    format!(
        "{:04}-{:02}-{:02}  {:02}:{:02}",
        t.tm_year as i64 + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Issue {
    Steam,
    Conflict,
    Space,
    Permission,
    Network,
    Catalogue,
    Busy,
    Check,
    Other,
}

impl Issue {
    pub fn classify(detail: &str, requested: bool) -> Self {
        let message = detail.to_ascii_lowercase();
        let has = |parts: &[&str]| parts.iter().any(|p| message.contains(p));
        if requested {
            Self::Check
        } else if has(&["close steam and running games"]) {
            Self::Steam
        } else if has(&[
            "no space left",
            "not enough disk space",
            "insufficient disk space",
        ]) {
            Self::Space
        } else if has(&[
            "permission denied",
            "not authorized",
            "access denied",
            "operation not permitted",
        ]) {
            Self::Permission
        } else if has(&["already exists", "file exists", "refusing to overwrite"]) {
            Self::Conflict
        } else if has(&[
            "could not resolve host",
            "network is unreachable",
            "connection refused",
            "connection timed out",
            "couldn't resolve host",
        ]) {
            Self::Network
        } else if has(&[
            "flathub catalogue",
            "no verified stable flatpak",
            "selected flathub scope",
        ]) {
            Self::Catalogue
        } else if has(&[
            "operation is active",
            "operation is in progress",
            "resource busy",
        ]) {
            Self::Busy
        } else {
            Self::Other
        }
    }

    pub fn hint(self) -> (&'static str, &'static str) {
        match self {
            Self::Steam => (
                "请先退出 Steam 和游戏，再刷新并重新预览。",
                "Quit Steam and games, refresh, then preview again.",
            ),
            Self::Conflict => (
                "目标已存在。请核对现有文件和备份，避免覆盖。",
                "The destination exists. Check the files and backups before retrying.",
            ),
            Self::Space => (
                "空间不足。请检查目标磁盘的可用空间。",
                "Check free space on the destination drive.",
            ),
            Self::Permission => (
                "权限不足。请核对所选范围和目录权限。",
                "Check the selected scope and directory permissions.",
            ),
            Self::Network => (
                "连接失败。请检查网络和软件源是否可用。",
                "Check your connection and the software source.",
            ),
            Self::Catalogue => (
                "无法核实软件版本。请检查所选范围的 Flathub 源。",
                "Check the Flathub source in the selected scope.",
            ),
            Self::Busy => (
                "资源正被使用。请等待其他操作结束再刷新。",
                "Wait for other operations to finish, then refresh.",
            ),
            Self::Check => (
                "取消不保证回退。请刷新并核对实际状态。",
                "Cancellation may leave changes. Refresh and check the current state.",
            ),
            Self::Other => (
                "请刷新并核对当前状态，再决定是否重试。",
                "Refresh and check the current state before retrying.",
            ),
        }
    }
}

pub(super) fn destination(op: &str, success: bool) -> i32 {
    let op = op.strip_suffix("-flatpak").unwrap_or(op);
    match op {
        _ if op.starts_with("admin-hosts-") => 8,
        _ if op.starts_with("admin-") => 4,
        "shader-backup"
        | "compat-backup"
        | "proton-external-park"
        | "watt-remove"
        | "asklink-park"
        | "ubisoft-remove"
        | "epic-remove"
        | "battlenet-remove"
            if success =>
        {
            10
        }
        "shader-restore"
        | "compat-restore"
        | "proton-external-restore"
        | "watt-restore"
        | "asklink-restore"
        | "ubisoft-restore"
        | "epic-restore"
        | "battlenet-restore"
            if !success =>
        {
            10
        }
        "shader-backup" | "compat-backup" | "shader-restore" | "compat-restore" => 9,
        "ge-install"
        | "ge-remove"
        | "dw-install"
        | "dw-remove"
        | "cachy-install"
        | "cachy-remove"
        | "proton-external-park"
        | "proton-external-restore"
        | "proton-offline" => 13,
        "install"
        | "catalog-install"
        | "online-install"
        | "uninstall"
        | "update"
        | "flatpak-shortcut"
        | "flatpak-launch"
        | "flathub"
        | "flathub-mirror"
        | "toolbox-register-icons"
        | "toolbox-import-preferences"
        | "toolbox-legacy-park"
        | "toolbox-legacy-restore"
        | "toolbox-desktop-shortcut"
        | "vendor-guide" => 12,
        "shader-purge" | "compat-purge" => 10,
        _ if super::menus::is_clover_write(op) => 7,
        "clover-settings-apply"
        | "clover-settings-rollback"
        | "clover-settings-shortcut"
        | "clover-settings-draft" => 7,
        "steam-cache-reset"
        | "steam-cache-restore"
        | "steam-config-reset"
        | "steam-config-restore"
        | "gamescope-reset"
        | "gamescope-restore" => 8,
        "deck-calibrate-sticks" | "deck-calibrate-triggers" | "hosts-steam-draft" => 8,
        "game-install" | "game-launch" | "game-guide" | "game-steam-install"
        | "game-steam-launch" => 5,
        _ if ["asklink-", "watt-", "anydesk-", "krdc-"]
            .iter()
            .any(|prefix| op.starts_with(prefix)) =>
        {
            12
        }
        _ if op.starts_with("zram-")
            || op.starts_with("ntfs-")
            || op.starts_with("clover-")
            || op.starts_with("esp-") =>
        {
            4
        }
        _ if op.starts_with("decky-")
            || op.starts_with("lsfg-")
            || op.starts_with("ubisoft-")
            || op.starts_with("epic-")
            || op.starts_with("battlenet-") =>
        {
            5
        }
        _ => 0,
    }
}

fn row(entry: &Entry) -> super::TaskRow {
    let render = |en| {
        let mut status = match (entry.success, en) {
            (true, _) => super::executor::Effect::for_op(&entry.op).status(en),
            (false, true) => "Not completed",
            (false, false) => "未完成",
        }
        .to_owned();
        if entry.cancel_requested {
            status.push_str(if en {
                " · Cancel requested"
            } else {
                " · 已请求取消"
            });
        }
        if entry.system {
            status.push_str(if en { " · System" } else { " · 系统范围" });
        }
        if let Some(ms) = entry.elapsed_ms {
            status.push_str(&format!(
                " · {:.1} {}",
                ms as f64 / 1000.,
                if en { "s" } else { "秒" }
            ));
        }
        status
    };
    let (zh, en) = if entry.success {
        ("", "")
    } else {
        entry
            .issue
            .unwrap_or(if entry.cancel_requested {
                Issue::Check
            } else {
                Issue::Other
            })
            .hint()
    };
    super::TaskRow {
        stamp: time(entry.at).into(),
        zh: super::menus::title(&entry.op, false).into(),
        en: super::menus::title(&entry.op, true).into(),
        status_zh: render(false).into(),
        status_en: render(true).into(),
        hint_zh: zh.into(),
        hint_en: en.into(),
        success: entry.success,
        requested: entry.cancel_requested,
        page: destination(&entry.op, entry.success),
        group: match entry.op.split('-').next().unwrap_or_default() {
            // Failed installs return to discovery; successful removals do not
            // send users looking for a product in the installed list.
            "catalog" | "online" | "install" if !entry.success => 0,
            "uninstall" if entry.success => 0,
            "proton" | "ge" | "dw" | "cachy" => {
                let op = entry.op.strip_suffix("-flatpak").unwrap_or(&entry.op);
                i32::from(entry.success || !(op.ends_with("-install") || op == "proton-offline"))
            }
            "flathub" => 2,
            "watt" | "asklink" | "anydesk" | "krdc" | "toolbox" | "vendor" => 3,
            "flatpak" | "install" | "catalog" | "online" | "uninstall" | "update" => 1,
            "ntfs" if super::menus::is_ntfs_repair(&entry.op) => 3,
            "ntfs" | "ubisoft" | "epic" | "battlenet" => 1,
            "clover" | "esp" | "lsfg" => 2,
            "decky" => 3,
            _ => 0,
        },
    }
}

/// Search only the already-sanitized display fields. Switching languages
/// should not invalidate a search or expose raw command output or targets.
pub(super) fn matches_query(row: &super::TaskRow, query: &str) -> bool {
    let fields = [
        &row.zh,
        &row.en,
        &row.stamp,
        &row.status_zh,
        &row.status_en,
        &row.hint_zh,
        &row.hint_en,
    ]
    .map(|value| value.to_lowercase());
    query
        .split_whitespace()
        .all(|word| fields.iter().any(|field| field.contains(word)))
}

pub(super) fn show(app: &Toolbox, entries: io::Result<Vec<Entry>>) {
    app.set_history_failed(entries.is_err());
    let rows = entries
        .unwrap_or_default()
        .iter()
        .map(row)
        .collect::<Vec<_>>();
    let recent = |en: bool| match rows.first() {
        Some(r) if en => format!("{}   {}   {}", r.stamp, r.en, r.status_en),
        Some(r) => format!("{}   {}   {}", r.stamp, r.zh, r.status_zh),
        None => match (app.get_history_failed(), en) {
            (true, true) => "History unavailable.",
            (true, false) => "无法读取任务历史。",
            (false, true) => "No tasks yet.",
            (false, false) => "暂无任务记录。",
        }
        .to_owned(),
    };
    app.set_recent_zh(recent(false).into());
    app.set_recent_en(recent(true).into());
    app.set_task_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_links_open_the_matching_tab_without_replaying_operations() {
        for (op, page, group) in [
            ("flatpak-launch", 12, 1),
            ("flathub-mirror", 12, 2),
            ("watt-install", 12, 3),
            ("asklink-stage", 12, 3),
            ("toolbox-legacy-restore", 12, 3),
            ("admin-hosts-clean", 8, 0),
            ("admin-zram-set", 4, 0),
            ("toolbox-import-preferences", 12, 3),
            ("game-steam-install", 5, 0),
            ("clover-vendor-install-park", 7, 2),
            ("clover-primary-reinstall", 7, 2),
            ("clover-tree-recover", 7, 2),
            ("clover-loader-update", 7, 2),
            ("esp-image-rehearse", 4, 2),
            ("ntfs-image-boot-rehearse", 4, 3),
            ("shader-purge", 10, 0),
        ] {
            let item = row(&Entry {
                op: op.into(),
                at: 1,
                system: false,
                success: true,
                cancel_requested: false,
                elapsed_ms: None,
                issue: None,
            });
            assert_eq!((item.page, item.group), (page, group), "{op}");
        }
    }

    #[test]
    fn task_links_account_for_outcome_and_flatpak_steam() {
        for (op, success, expected) in [
            ("catalog-install", false, (12, 0)),
            ("online-install", true, (12, 1)),
            ("uninstall", true, (12, 0)),
            ("uninstall", false, (12, 1)),
            ("ge-install-flatpak", false, (13, 0)),
            ("dw-install", true, (13, 1)),
            ("cachy-remove", false, (13, 1)),
            ("proton-offline", false, (13, 0)),
            ("proton-external-restore", true, (13, 1)),
            ("ntfs-check", false, (4, 3)),
        ] {
            let item = row(&Entry {
                op: op.into(),
                at: 1,
                system: false,
                success,
                cancel_requested: false,
                elapsed_ms: None,
                issue: None,
            });
            assert_eq!((item.page, item.group), expected, "{op}");
        }
    }

    #[test]
    fn old_history_has_no_invented_duration_and_can_open_recovery() {
        let entry:Entry=serde_json::from_str(r#"{"op":"shader-backup","at":42,"success":true,"cancel_requested":false,"system":false}"#).unwrap();
        assert_eq!(entry.elapsed_ms, None);
        assert_eq!(row(&entry).status_en, "Done");
        assert_eq!(row(&entry).page, 10);
        assert_eq!(destination("proton-external-park-flatpak", true), 10);
        assert_eq!(destination("proton-external-park-flatpak", false), 13);
        assert_eq!(destination("compat-restore", false), 10);
        assert_eq!(destination("compat-restore", true), 9);
        assert_eq!(destination("compat-purge", true), 10);
        assert_eq!(destination("unknown", true), 0);
    }

    #[test]
    fn failure_hints_keep_raw_details_out_of_history() {
        for (detail, issue) in [
            ("No space left on device", Issue::Space),
            ("Permission denied", Issue::Permission),
            ("Could not resolve host", Issue::Network),
            (
                "Close Steam and running games before making this change.",
                Issue::Steam,
            ),
            ("This Proton version already exists", Issue::Conflict),
            (
                "Another external Proton operation is in progress.",
                Issue::Busy,
            ),
            ("Unexpected Flathub catalogue row", Issue::Catalogue),
            ("unrecognized", Issue::Other),
        ] {
            let reason = Issue::classify(&format!("{detail} /home/example/private"), false);
            assert_eq!(reason, issue);
            let e = Entry {
                op: "catalog-install".to_owned(),
                at: 41,
                system: true,
                success: false,
                cancel_requested: false,
                elapsed_ms: Some(1234),
                issue: Some(reason),
            };
            let json = serde_json::to_string(&e).unwrap();
            assert!(!json.contains("private") && !json.contains(detail));
            let row = row(&serde_json::from_str(&json).unwrap());
            assert!(row.status_en.contains("1.2 s") && row.status_zh.contains("系统范围"));
            assert!(!row.hint_en.is_empty() && !row.hint_zh.is_empty());
        }
        assert_eq!(Issue::classify("Permission denied", true), Issue::Check);
    }

    #[test]
    fn bounded_private_history_preserves_unreadable_data() {
        let dir = tempfile::tempdir().unwrap();
        for at in 0..55 {
            append(
                dir.path(),
                Entry {
                    at,
                    op: "update".into(),
                    system: false,
                    success: true,
                    cancel_requested: false,
                    elapsed_ms: None,
                    issue: None,
                },
            )
            .unwrap();
        }
        let rows = read(dir.path()).unwrap();
        assert_eq!((rows.len(), rows[0].at, rows[49].at), (50, 54, 5));
        let file = dir.path().join("activity.json");
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
        fs::write(&file, "broken").unwrap();
        assert!(append(dir.path(), rows.into_iter().next().unwrap()).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "broken");
    }
}
