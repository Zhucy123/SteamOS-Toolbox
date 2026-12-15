//! Read-only models. Selecting a row still goes through Action::parse and confirmation.
use super::{LibraryRow, ProtonRow, Toolbox, View, history};
use std::{ffi::CString, os::unix::ffi::OsStrExt, path::Path};
use steamdeck_toolbox::{
    asklink, cache,
    launchers::{self, Vendor},
    maintenance::CacheTargets,
    proton::{self, LocalState, SteamTarget},
    size, system, watt,
};

#[derive(Default)]
pub(super) struct Snapshot {
    rows: Vec<LibraryRow>,
    steam: [bool; 2],
    versions: Vec<ProtonRow>,
    versions_failed: bool,
    storage: Option<(u64, u64)>,
    history: Option<std::io::Result<Vec<history::Entry>>>,
}

fn home_storage() -> Option<(u64, u64)> {
    let home = std::env::var_os("HOME")?;
    let path = CString::new(home.as_bytes()).ok()?;
    let mut data = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: statvfs initializes the struct on success. The path lives through the call.
    if unsafe { libc::statvfs(path.as_ptr(), data.as_mut_ptr()) } != 0 {
        return None;
    }
    let data = unsafe { data.assume_init() };
    let total = data.f_blocks.checked_mul(data.f_frsize)?;
    let free = data.f_bavail.checked_mul(data.f_frsize)?;
    (total > 0 && free <= total).then_some((free, total))
}

impl Snapshot {
    pub fn read(view: View) -> Self {
        let mut result = Self::default();
        let platform = system::BuildArchitecture::current().allows_platform_tools();
        if platform && matches!(view, View::ProtonSetup) {
            for (index, client) in SteamTarget::ALL.into_iter().enumerate() {
                if let Some(inventory) = proton::local_versions(client) {
                    result.steam[index] = true;
                    match inventory {
                        Ok(rows) => result.versions.extend(
                            rows.into_iter()
                                .map(|(name, state)| version_row(client, &name, state)),
                        ),
                        Err(_) => result.versions_failed = true,
                    }
                }
            }
        }
        if matches!(view, View::System | View::History) {
            result.history = Some(history::load());
        }
        if matches!(view, View::System) {
            result.storage = home_storage();
        }
        if platform && matches!(view, View::Library | View::Recovery) {
            result.steam(CacheTargets::discover(), matches!(view, View::Recovery));
            if matches!(view, View::Recovery) {
                result.other_backups();
            }
        }
        result
    }

    fn add(&mut self, op: &str, target: &str, name: &str, zh: &str, en: &str) {
        self.rows.push(LibraryRow {
            location: target
                .split_once('@')
                .map(|(id, path)| {
                    format!(
                        "AppID {id}   ·   {}",
                        path.strip_suffix("/steamapps").unwrap_or(path)
                    )
                })
                .unwrap_or_default()
                .into(),
            usage: Default::default(),
            usage_key: Default::default(),
            measurable: matches!(
                op,
                "shader-backup" | "shader-restore" | "compat-backup" | "compat-restore"
            ),
            op: op.into(),
            target: target.into(),
            name: name.into(),
            zh: zh.into(),
            en: en.into(),
        });
    }

    fn steam(&mut self, targets: CacheTargets, restore: bool) {
        let groups = if restore {
            [
                (
                    targets.shader_backups,
                    "shader-restore",
                    "着色器备份",
                    "Shader backup",
                ),
                (
                    targets.prefix_backups,
                    "compat-restore",
                    "Proton 前缀备份",
                    "Prefix backup",
                ),
            ]
        } else {
            [
                (targets.shaders, "shader-backup", "着色器缓存", "Shaders"),
                (
                    targets.prefixes,
                    "compat-backup",
                    "Proton 前缀",
                    "Proton prefix",
                ),
            ]
        };
        let mut names = std::collections::HashMap::new();
        for (ids, op, zh, en) in groups {
            for target in ids {
                let Some((id, library)) = target.split_once('@') else {
                    continue;
                };
                let title = names.entry(target.clone()).or_insert_with(|| {
                    id.parse()
                        .ok()
                        .and_then(|id| cache::game_title(Path::new(library), id))
                        .unwrap_or_else(|| format!("AppID {id}"))
                });
                self.add(op, &target, title, zh, en);
            }
        }
        self.rows
            .sort_by(|a, b| a.name.cmp(&b.name).then(a.target.cmp(&b.target)));
    }

    fn other_backups(&mut self) {
        for client in SteamTarget::ALL {
            let op = match client {
                SteamTarget::Native => "proton-external-restore",
                SteamTarget::Flatpak => "proton-external-restore-flatpak",
            };
            if let Ok(names) = proton::parked_external(client) {
                for name in names {
                    self.add(op, &name, &name, client.label(false), client.label(true));
                }
            }
        }
        for vendor in Vendor::ALL {
            if matches!(launchers::inspect(vendor), Ok(launchers::Installed::Parked)) {
                let op = match vendor {
                    Vendor::Ubisoft => "ubisoft-restore",
                    Vendor::Epic => "epic-restore",
                    Vendor::BattleNet => "battlenet-restore",
                };
                self.add(op, "", vendor.name(), "启动器前缀", "Launcher prefix");
            }
        }
        if matches!(asklink::availability(), asklink::State::Parked) {
            self.add("asklink-restore", "", "AskLink", "已移出", "Parked");
        }
        if matches!(watt::inspect(), watt::Status::Parked) {
            self.add("watt-restore", "", "Watt Toolkit", "已移出", "Parked");
        }
    }

    pub fn apply(self, app: &Toolbox) {
        if app.get_page() == 13 && self.steam != [true, true] {
            app.set_steam_client(
                match self.steam {
                    [true, false] => "native",
                    [false, true] => "flatpak",
                    _ => "",
                }
                .into(),
            );
        }
        app.set_proton_rows(slint::ModelRc::new(slint::VecModel::from(self.versions)));
        app.set_versions_failed(self.versions_failed);
        app.set_native_available(self.steam[0]);
        app.set_flatpak_available(self.steam[1]);
        app.invoke_stop_measure();
        app.set_library_rows(slint::ModelRc::new(slint::VecModel::from(self.rows)));
        if let Some((free, total)) = self.storage {
            app.set_storage(format!("{} / {}", size(free), size(total)).into());
            app.set_usage(1.0 - free as f32 / total as f32);
        } else {
            app.set_storage("".into());
            app.set_usage(0.0);
        }
        if let Some(entries) = self.history {
            history::show(app, entries);
        }
    }
}

fn version_row(client: SteamTarget, name: &str, state: LocalState) -> ProtonRow {
    let (op, zh, en) = match state {
        LocalState::Managed => {
            let op = if proton::valid_ge_tag(name) {
                "ge-remove"
            } else if proton::valid_cachy_tag(name) {
                "cachy-remove"
            } else if proton::XzFamily::Dw.valid_tag(name) {
                "dw-remove"
            } else {
                ""
            };
            (op, "工具箱管理", "Managed")
        }
        LocalState::External => ("proton-external-park", "外部安装", "External"),
        LocalState::Parked => ("proton-external-restore", "已移出", "Parked"),
        LocalState::Unavailable => ("", "目录异常或同名冲突", "Invalid or conflicting directory"),
    };
    let suffix = if !op.is_empty() && client == SteamTarget::Flatpak {
        "-flatpak"
    } else {
        ""
    };
    ProtonRow {
        name: name.into(),
        op: format!("{op}{suffix}").into(),
        zh: format!("{} · {zh}", client.label(false)).into(),
        en: format!("{} · {en}", client.label(true)).into(),
        park: state == LocalState::External,
        restore: state == LocalState::Parked,
    }
}

/// Only insert the acknowledgement typed for this backup. The action parser
/// independently requires the same phrase for every prefix deletion.
fn deletion_target(row: &LibraryRow, ack: &str) -> Option<(&'static str, String)> {
    match (row.op.as_str(), ack) {
        ("shader-restore", "") => Some(("shader-purge", row.target.to_string())),
        ("compat-restore", "#DELETE-SAVES") => {
            let (id, library) = row.target.split_once('@')?;
            Some(("compat-purge", format!("{id}{ack}@{library}")))
        }
        _ => None,
    }
}

fn library_matches(row: &LibraryRow, query: &str, kind: i32) -> bool {
    let group = match row.op.as_str() {
        "shader-backup" | "shader-restore" => 1,
        "compat-backup" | "compat-restore" => 2,
        _ => 3,
    };
    (kind == 0 || kind == group)
        && [&row.name, &row.target, &row.zh, &row.en, &row.location]
            .iter()
            .any(|field| field.to_lowercase().contains(query))
}

fn matches_app(label: &str, id: &str, query: &str) -> bool {
    use steamdeck_toolbox::catalog;
    query.is_empty()
        || label.to_lowercase().contains(query)
        || id.to_lowercase().contains(query)
        || catalog::matches_query(id, query)
}

/// Only one recursive scan runs at a time. Ignore results for an old page model.
pub(super) fn bind(app: &Toolbox) {
    use slint::{ComponentHandle, Model, ModelExt, ModelRc};
    app.on_selected_apps(super::refresh::selected_apps);
    app.on_filter_apps(|items, query, scope, category| {
        let query = query.trim().to_lowercase();
        if query.is_empty() && scope == 0 && category == 0 {
            return items;
        }
        ModelRc::new(items.filter(move |row| {
            (category == 0 || row.category == category)
                && (scope == 0 || (scope == 1 && row.user) || (scope == 2 && row.system))
                && matches_app(&format!("{} {}", row.name_zh, row.name_en), &row.id, &query)
        }))
    });
    app.on_search_tasks(|items, query| {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return items;
        }
        ModelRc::new(items.filter(move |row| history::matches_query(row, &query)))
    });
    app.on_filter_tasks(|items, filter| {
        if filter == 0 {
            return items;
        }
        ModelRc::new(items.filter(move |row| match filter {
            1 => !row.success,
            2 => row.success,
            3 => row.requested,
            _ => false,
        }))
    });
    app.on_library_count(|rows| rows.iter().filter(|row| row.measurable).count() as i32);
    app.on_filter_library(|items, query, kind, by_size| {
        let query = query.trim().to_lowercase();
        let rows = if query.is_empty() && kind == 0 {
            items
        } else {
            ModelRc::new(items.filter(move |row| library_matches(row, &query, kind)))
        };
        if by_size {
            ModelRc::new(rows.sort_by(largest_first))
        } else {
            rows
        }
    });
    let weak = app.as_weak();
    app.on_preview_purge(move |row, acknowledgment| {
        let Some(app) = weak.upgrade() else { return };
        if app.get_page() == 10
            && app.get_library_rows().iter().any(|current| {
                current.measurable && current.op == row.op && current.target == row.target
            })
            && let Some((op, target)) = deletion_target(&row, &acknowledgment)
        {
            app.invoke_preview(op.into(), false, target.into());
        }
    });
    bind_usage_scan(app);
}

fn largest_first(a: &LibraryRow, b: &LibraryRow) -> std::cmp::Ordering {
    b.usage_key
        .cmp(&a.usage_key)
        .then_with(|| a.name.cmp(&b.name))
        .then_with(|| a.target.cmp(&b.target))
}

#[derive(Default)]
struct UsageTotal {
    bytes: u64,
    readable: usize,
    partial: bool,
}

impl UsageTotal {
    fn record(&mut self, row: &mut LibraryRow, result: Option<cache::Size>) {
        let Some(s) = result else {
            self.partial = true;
            row.usage = "—".into();
            row.usage_key = Default::default();
            return;
        };
        self.readable += 1;
        self.bytes = self.bytes.saturating_add(s.bytes);
        self.partial |= s.skipped != 0;
        // Keep the exact u64 ordering across Slint's 32-bit numeric boundary.
        row.usage_key = format!("{:020}", s.bytes).into();
        row.usage = if s.skipped == 0 {
            size(s.bytes)
        } else {
            format!("≥ {}", size(s.bytes))
        }
        .into();
    }

    fn summary(&self, count: usize) -> String {
        if self.readable == 0 {
            return format!("0 / {count} · —");
        }
        let prefix = if self.partial { "≥ " } else { "" };
        format!("{} / {count} · {prefix}{}", self.readable, size(self.bytes))
    }
}

fn bind_usage_scan(app: &Toolbox) {
    use slint::{ComponentHandle, Model, ModelRc, VecModel};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use steamdeck_toolbox::maintenance::{Request, UsageScan};

    // Each scan owns a flag. A page change or a refreshed model invalidates
    // queued UI updates too, even when both pages contain identical AppIDs.
    let active = std::rc::Rc::new(std::cell::RefCell::new(None::<Arc<AtomicBool>>));
    let weak = app.as_weak();
    let current = active.clone();
    app.on_stop_measure(move || {
        if let Some(flag) = current.borrow_mut().take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(app) = weak.upgrade() {
            app.set_measuring(false);
            app.set_usage_progress("".into());
            app.set_largest_first(false);
        }
    });
    let weak = app.as_weak();
    app.on_measure(move |selected, batch| {
        let Some(app) = weak.upgrade() else { return };
        if app.get_measuring()
            || app.get_busy()
            || app.get_confirming()
            || app.get_inventory_pending()
            || !matches!(app.get_page(), 9 | 10)
        {
            return;
        }
        let chosen: std::collections::BTreeSet<_> = selected
            .iter()
            .filter(|row| row.measurable)
            .map(|row| (row.op, row.target))
            .collect();
        let mut rows: Vec<_> = app.get_library_rows().iter().collect();
        let jobs: Vec<_> = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                if !row.measurable || !chosen.contains(&(row.op.clone(), row.target.clone())) {
                    return None;
                }
                Some((index, Request::parse(&row.op, &row.target).ok()?))
            })
            .collect();
        let count = jobs.len();
        if count == 0 {
            return;
        }
        let flag = Arc::new(AtomicBool::new(false));
        *active.borrow_mut() = Some(flag.clone());
        app.set_measuring(true);
        app.set_usage_progress(format!("0 / {count}").into());
        let weak = weak.clone();
        std::thread::spawn(move || {
            let scan = UsageScan::discover();
            let stopped = || flag.load(Ordering::Relaxed);
            let mut total = UsageTotal::default();
            let mut last = std::time::Instant::now();
            for (done, (index, request)) in jobs.into_iter().enumerate() {
                if stopped() {
                    return;
                }
                total.record(&mut rows[index], scan.size(&request, stopped).ok());
                if last.elapsed().as_millis() >= 120 {
                    let progress = format!("{} / {count}", done + 1);
                    let guard = flag.clone();
                    if weak
                        .upgrade_in_event_loop(move |app| {
                            if !guard.load(Ordering::Relaxed) {
                                app.set_usage_progress(progress.into());
                            }
                        })
                        .is_err()
                    {
                        return;
                    }
                    last = std::time::Instant::now();
                }
            }
            let _ = weak.upgrade_in_event_loop(move |app| {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                app.set_measuring(false);
                if app.get_busy() || app.get_inventory_pending() {
                    app.invoke_stop_measure();
                    return;
                }
                app.set_library_rows(ModelRc::new(VecModel::from(rows)));
                app.set_usage_progress(if batch {
                    total.summary(count).into()
                } else {
                    "".into()
                });
                app.set_largest_first(batch);
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_sort_distinguishes_rounded_ties_and_flags_incomplete_results() {
        let mut total = UsageTotal::default();
        let mut snap = Snapshot::default();
        for (id, bytes) in [(1, Some(1 << 36)), (2, None), (3, Some((1 << 36) + 1))] {
            snap.add(
                "shader-backup",
                &format!("{id}@/Games/steamapps"),
                "Game",
                "",
                "",
            );
            total.record(
                snap.rows.last_mut().unwrap(),
                bytes.map(|bytes| cache::Size { bytes, skipped: 0 }),
            );
        }
        assert_eq!(total.summary(3), "2 / 3 · ≥ 128.0 GiB");
        snap.rows.sort_by(largest_first);
        assert_eq!(snap.rows[0].usage, snap.rows[1].usage);
        assert_eq!(snap.rows[0].target, "3@/Games/steamapps");
        assert_eq!(snap.rows[2].usage, "—");
        let mut total = UsageTotal::default();
        total.record(
            &mut snap.rows[0],
            Some(cache::Size {
                bytes: 1,
                skipped: 1,
            }),
        );
        assert_eq!(total.summary(1), "1 / 1 · ≥ 1 B");
    }

    #[test]
    fn deletion_requires_the_exact_acknowledgment_for_the_selected_backup() {
        let mut snap = Snapshot::default();
        let target = "42@/media/Game@Disk/steamapps";
        snap.add("compat-restore", target, "Test", "", "");
        snap.add("shader-restore", target, "Test", "", "");
        snap.add("compat-backup", target, "Test", "", "");
        snap.add("epic-restore", "", "Test", "", "");
        for ack in ["", "DELETE-SAVES", "#DELETE-SAVES ", "#delete-saves"] {
            assert!(deletion_target(&snap.rows[0], ack).is_none());
        }
        let (op, selected) = deletion_target(&snap.rows[0], "#DELETE-SAVES").unwrap();
        assert_eq!(op, "compat-purge");
        assert_eq!(selected, "42#DELETE-SAVES@/media/Game@Disk/steamapps");
        assert!(steamdeck_toolbox::maintenance::Request::parse(op, &selected).is_ok());
        assert_eq!(
            deletion_target(&snap.rows[1], ""),
            Some(("shader-purge", target.to_string()))
        );
        for row in &snap.rows[2..] {
            assert!(deletion_target(row, "#DELETE-SAVES").is_none());
            assert!(deletion_target(row, "").is_none());
        }
    }

    #[test]
    fn version_actions_keep_client_family_and_ownership() {
        use steamdeck_toolbox::{actions::Action, flatpak::Scope};
        for client in SteamTarget::ALL {
            for (name, state, op) in [
                ("GE-Proton11-17", LocalState::Managed, "ge-remove"),
                ("dwproton-11.0-18", LocalState::Managed, "dw-remove"),
                (
                    "cachyos-11.0-20261015-slr",
                    LocalState::Managed,
                    "cachy-remove",
                ),
                (
                    "dwproton-11.0-18-x86_64",
                    LocalState::External,
                    "proton-external-park",
                ),
                (
                    "GE-Proton11-17",
                    LocalState::Parked,
                    "proton-external-restore",
                ),
            ] {
                let row = version_row(client, name, state);
                assert_eq!(
                    row.op.as_str(),
                    format!(
                        "{op}{}",
                        if client == SteamTarget::Flatpak {
                            "-flatpak"
                        } else {
                            ""
                        }
                    )
                );
                assert!(Action::parse(&row.op, Scope::User, &row.name).is_ok());
                assert!(Action::parse(&row.op, Scope::System, &row.name).is_err());
            }
            assert!(
                version_row(client, "GE-Proton11-17", LocalState::Unavailable)
                    .op
                    .is_empty()
            );
        }
    }

    #[test]
    fn library_type_and_search_preserve_the_exact_library() {
        let mut snap = Snapshot::default();
        let target = "23@/media/My@Drive/steamapps";
        snap.add("shader-backup", target, "Example", "着色器", "Shaders");
        snap.add("compat-backup", target, "Example", "前缀", "Prefix");
        snap.add("epic-restore", "", "Epic", "启动器", "Launcher");
        assert_eq!(snap.rows[0].location, "AppID 23   ·   /media/My@Drive");
        assert_eq!(snap.rows[0].target, target);
        for (idx, row) in snap.rows.iter().enumerate() {
            assert!(library_matches(row, "", idx as i32 + 1));
            assert_eq!(library_matches(row, "my@drive", 1), idx == 0);
            assert_eq!(library_matches(row, "example", 0), idx != 2);
        }
    }

    #[test]
    fn installed_search_uses_catalog_labels_and_aliases() {
        assert!(super::matches_app(
            "Linux QQ",
            "com.qq.QQ",
            "com.tencent.qq"
        ));
        assert!(super::matches_app(
            "Google Chrome",
            "com.google.Chrome",
            "浏览器"
        ));
        assert!(!super::matches_app(
            "Chromium",
            "org.chromium.Chromium",
            "google"
        ));
    }
    #[test]
    fn recovery_uses_current_backups_and_preserves_identical_ids_in_distinct_libraries() {
        let mut model = Snapshot::default();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let targets = [a.path(), b.path()].map(|p| format!("123@{}/steamapps", p.display()));
        model.steam(
            CacheTargets {
                shaders: vec!["12@/active/steamapps".into()],
                prefix_backups: targets.to_vec(),
                ..Default::default()
            },
            true,
        );
        assert_eq!(model.rows.len(), 2);
        for row in model.rows {
            assert!(targets.iter().any(|v| v == row.target.as_str()));
            assert_eq!(row.op.as_str(), "compat-restore");
            assert!(
                steamdeck_toolbox::actions::Action::parse(
                    &row.op,
                    steamdeck_toolbox::flatpak::Scope::User,
                    &row.target
                )
                .is_ok()
            );
        }
    }
}
