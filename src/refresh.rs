//! Desktop reads may finish after navigation or another operation.
use super::{CatalogRow, Toolbox, View, report};
use slint::ComponentHandle;
use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use steamdeck_toolbox::{catalog, flatpak};

/// At most one reader per page. A newer request for that page replaces any
/// queued refresh, without making other pages wait on disk or network I/O.
#[derive(Default)]
struct Reads {
    latest: AtomicU64,
    pages: Mutex<HashMap<View, u64>>,
}

impl Reads {
    fn schedule(&self, view: View) -> Option<u64> {
        let ticket = self.latest.fetch_add(1, Ordering::Relaxed) + 1;
        self.pages
            .lock()
            .unwrap()
            .insert(view, ticket)
            .is_none()
            .then_some(ticket)
    }

    fn next(&self, view: View, finished: u64) -> Option<u64> {
        let mut pages = self.pages.lock().unwrap();
        let queued = pages[&view];
        if queued != finished && self.current(queued) {
            return Some(queued);
        }
        pages.remove(&view);
        None
    }

    fn current(&self, ticket: u64) -> bool {
        self.latest.load(Ordering::Relaxed) == ticket
    }
}

#[derive(Default, Clone)]
pub(super) struct Refresh(Arc<Reads>);

impl Refresh {
    pub(super) fn invalidate(&self) {
        self.0.latest.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn start(&self, app: &Toolbox) {
        let view = View::from_index(app.get_page());
        if view == View::Directory {
            // No probes, network work or stale inventory when browsing categories.
            self.invalidate();
            app.set_inventory_pending(false);
            app.set_busy(false);
            return;
        }
        // After an operation the user may navigate while the inventory refreshes.
        // Don't offer another mutation against the pre-operation list.
        app.set_inventory_pending(matches!(
            view,
            View::Software | View::Library | View::Recovery | View::ProtonSetup
        ));
        if view == View::Software && slint::Model::row_count(&app.get_catalog_rows()) == 0 {
            // Local search and browsing do not require a completed Flatpak query.
            set_catalog(app, flatpak::Status::Failed, flatpak::Status::Failed);
        }
        if matches!(view, View::Library | View::Recovery) {
            // Game data and recovery share a model but have different actions.
            app.set_library_rows(Default::default());
        }
        let Some(mut ticket) = self.0.schedule(view) else {
            return;
        };
        let reads = self.0.clone();
        let weak = app.as_weak();
        std::thread::spawn(move || {
            loop {
                let data = report(view);
                let snapshot = super::desktop::Snapshot::read(view);
                let catalog = catalog_state(view);
                if let Some(newer) = reads.next(view, ticket) {
                    ticket = newer;
                    continue;
                }
                if !reads.current(ticket) {
                    break;
                }
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if !reads.current(ticket) {
                        return;
                    }
                    snapshot.apply(&app);
                    if view == View::System {
                        app.set_device_label(data.device.into());
                        app.set_specs(data.specs.into());
                    }
                    let options = |items: Vec<super::CommandChoice>| {
                        slint::ModelRc::new(slint::VecModel::from(items))
                    };
                    if matches!(view, View::Gaming | View::Advanced) {
                        app.set_tab_reports(options(
                            data.sections
                                .into_iter()
                                .map(|(zh, en)| super::CommandChoice {
                                    zh: zh.trim().into(),
                                    en: en.trim().into(),
                                    ..Default::default()
                                })
                                .collect(),
                        ));
                    }
                    if view == View::Gaming {
                        let directories = |items: Vec<String>| {
                            let prompt = super::CommandChoice {
                                zh: "选择插件目录".into(),
                                en: "Select a plugin folder".into(),
                                ..Default::default()
                            };
                            options(
                                std::iter::once(prompt)
                                    .chain(items.into_iter().map(|name| super::CommandChoice {
                                        en: name.as_str().into(),
                                        zh: name.into(),
                                        ..Default::default()
                                    }))
                                    .collect(),
                            )
                        };
                        app.set_plugin_active(directories(data.plugin_dirs.0));
                        app.set_plugin_saved(directories(data.plugin_dirs.1));
                    }
                    app.set_decky_releases(options(data.decky_releases));
                    app.set_swap_devices(options(data.swaps));
                    app.set_ntfs_volumes(options(data.volumes));
                    app.set_ntfs_partitions(options(data.partitions));
                    if let Some((system, user)) = catalog {
                        set_catalog(&app, system, user);
                    }
                    app.set_inventory_pending(false);
                    let mounts = |items: Vec<&'static str>| {
                        slint::ModelRc::new(slint::VecModel::from(
                            items
                                .into_iter()
                                .map(slint::SharedString::from)
                                .collect::<Vec<_>>(),
                        ))
                    };
                    app.set_clover_mounts(mounts(data.clover_mounts));
                    app.set_clover_vendor_mounts(mounts(data.clover_vendor_mounts));
                    app.set_clover_install_mounts(mounts(data.clover_install_mounts));
                    app.set_clover_primary_targets(slint::ModelRc::new(slint::VecModel::from(
                        data.clover_primary_targets
                            .into_iter()
                            .map(slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    )));
                    app.set_asklink_state(data.asklink_state.into());
                    app.set_summary_zh(data.zh.into());
                    app.set_summary_en(data.en.into());
                    app.set_busy(false);
                });
                break;
            }
        });
    }
}

fn inventory(status: flatpak::Status) -> Option<Vec<flatpak::App>> {
    match status {
        flatpak::Status::Available(rows) => Some(rows),
        _ => None,
    }
}

// Stable keys shared with the software center's category selector.
// Unknown locally installed applications stay visible under Other.
pub(super) fn category(id: &str) -> i32 {
    catalog::category(id)
}

fn software_rows(
    user: &[flatpak::App],
    system: &[flatpak::App],
) -> (Vec<CatalogRow>, Vec<CatalogRow>) {
    let catalog = catalog::APPS
        .iter()
        .map(|&(zh, en, id)| CatalogRow {
            id: id.into(),
            category: category(id),
            version: Default::default(),
            name_zh: zh.into(),
            name_en: en.into(),
            user: user.iter().any(|app| catalog::matches_id(id, &app.id)),
            system: system.iter().any(|app| catalog::matches_id(id, &app.id)),
        })
        .collect();

    // Catalog entries represent products. Each installation keeps its real ID
    // and scope, even when the same product is installed in both locations.
    let mut installed = Vec::new();
    for (system, apps) in [(false, user), (true, system)] {
        for app in apps {
            let name = if app.name.is_empty() {
                &app.id
            } else {
                &app.name
            };
            installed.push(CatalogRow {
                id: app.id.as_str().into(),
                category: category(&app.id),
                version: app.version.as_str().into(),
                name_zh: name.as_str().into(),
                name_en: name.as_str().into(),
                user: !system,
                system,
            });
        }
    }
    installed.sort_by(|a, b| a.id.cmp(&b.id));
    (catalog, installed)
}

/// Build the review list from real, currently eligible targets. Never resolve
/// aliases here: a user and a system installation can have the very same ID.
/// A missing row makes the count differ from the selection, preventing preview.
pub(super) fn selected_apps(
    items: slint::ModelRc<CatalogRow>,
    selection: slint::SharedString,
    installed: bool,
    system: bool,
) -> slint::ModelRc<CatalogRow> {
    use slint::Model;
    let Ok(ids) = flatpak::app_ids(&selection) else {
        return Default::default();
    };
    // Preserve click order (also the preview order), and show each ID once
    // even if Flatpak reports several branches of the same app.
    let mut slots: HashMap<_, _> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), index))
        .collect();
    let mut rows = vec![None; ids.len()];
    for row in items.iter() {
        let eligible = if installed {
            row.system == system && row.user != system
        } else {
            !row.user && !row.system
        };
        if eligible && let Some(index) = slots.remove(row.id.as_str()) {
            rows[index] = Some(row);
            if slots.is_empty() {
                break;
            }
        }
    }
    slint::ModelRc::new(slint::VecModel::from(
        rows.into_iter().flatten().collect::<Vec<_>>(),
    ))
}

fn set_catalog(app: &Toolbox, system: flatpak::Status, user: flatpak::Status) {
    let (user, system) = (inventory(user), inventory(system));
    app.set_catalog_user_known(user.is_some());
    app.set_catalog_system_known(system.is_some());
    let (catalog, installed) = software_rows(
        user.as_deref().unwrap_or_default(),
        system.as_deref().unwrap_or_default(),
    );
    app.set_catalog_rows(slint::ModelRc::new(slint::VecModel::from(catalog)));
    app.set_installed_rows(slint::ModelRc::new(slint::VecModel::from(installed)));
}

fn catalog_state(view: View) -> Option<(flatpak::Status, flatpak::Status)> {
    if !matches!(view, View::Software) {
        return None;
    }
    let task = std::thread::spawn(|| flatpak::installed_for(Some(flatpak::Scope::System)));
    let user = flatpak::installed_for(Some(flatpak::Scope::User));
    Some((task.join().unwrap_or(flatpak::Status::Failed), user))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_reads_coalesce_without_blocking_navigation_or_replaying_stale_data() {
        let reads = Reads::default();
        let first = reads.schedule(View::Software).unwrap();
        let second = reads.schedule(View::Library).unwrap();
        assert!(!reads.current(first));
        assert!(reads.current(second));
        assert_eq!(reads.schedule(View::Software), None);
        assert_eq!(reads.schedule(View::Software), None);
        assert!(!reads.current(second));
        assert_eq!(reads.next(View::Library, second), None);
        let latest = reads.next(View::Software, first).unwrap();
        assert!(reads.current(latest));
        assert_eq!(reads.next(View::Software, latest), None);
        assert!(reads.pages.lock().unwrap().is_empty());
    }

    #[test]
    fn leaving_a_page_discards_queued_work_and_actions_invalidate_reads() {
        let refresh = Refresh::default();
        let reads = &refresh.0;
        let first = reads.schedule(View::DeckyStore).unwrap();
        assert_eq!(reads.schedule(View::DeckyStore), None);
        let other = reads.schedule(View::History).unwrap();
        assert_eq!(reads.next(View::DeckyStore, first), None);
        refresh.invalidate();
        assert!(!reads.current(other));
        assert!(reads.schedule(View::DeckyStore).is_some());
    }

    #[test]
    fn curated_apps_and_aliases_have_consistent_categories() {
        for (_, _, id) in catalog::APPS {
            assert!((1..=6).contains(&category(id)), "{id}");
            for alias in catalog::candidates(id) {
                assert_eq!(category(alias), category(id));
            }
        }
        assert_eq!(category("local.example.App"), 7);
    }

    fn installed(id: &str, location: &str) -> flatpak::App {
        flatpak::App {
            id: id.into(),
            name: String::new(),
            version: String::new(),
            installation: location.into(),
        }
    }

    fn review(
        rows: &[CatalogRow],
        selection: &str,
        installed: bool,
        system: bool,
    ) -> Vec<CatalogRow> {
        use slint::Model;
        let items = slint::ModelRc::new(slint::VecModel::from(rows.to_vec()));
        selected_apps(items, selection.into(), installed, system)
            .iter()
            .collect()
    }

    #[test]
    fn review_uses_exact_installed_scope_even_across_filters_and_aliases() {
        let (_, rows) = software_rows(
            &[
                installed("com.qq.QQ", "user"),
                installed("com.qq.QQ", "user"),
                installed("com.wps.Office", "user"),
            ],
            &[installed("com.qq.QQ", "system")],
        );
        let ids = "com.wps.Office, com.qq.QQ";
        let selected = review(&rows, ids, true, false);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].id, "com.wps.Office");
        assert_eq!(selected[1].id, "com.qq.QQ");
        assert!(selected.iter().all(|row| row.user && !row.system));
        let system = review(&rows, ids, true, true);
        assert_eq!(system.len(), 1);
        assert!(system[0].system && !system[0].user);
        let filtered = review(&rows[..1], ids, true, false);
        assert_eq!(selected.len() - filtered.len(), 1);
        assert!(review(&rows, "com.tencent.QQ", true, false).is_empty());
    }

    #[test]
    fn review_excludes_stale_invalid_and_already_installed_catalog_targets() {
        let (products, _) = software_rows(&[], &[installed("com.qq.QQ", "system")]);
        let ids = "com.tencent.QQ, org.unknown.App, com.wps.Office";
        for system in [false, true] {
            let rows = review(&products, ids, false, system);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, "com.wps.Office");
        }
        for ids in ["", "com.wps.Office, bad-id", "com.wps.Office,"] {
            assert!(review(&products, ids, false, false).is_empty());
        }
    }

    #[test]
    fn review_accepts_forty_targets_and_rejects_oversized_batches_as_a_whole() {
        let apps: Vec<_> = (0..41)
            .map(|n| installed(&format!("org.example.App{n}"), "user"))
            .collect();
        let (_, rows) = software_rows(&apps, &[]);
        let ids: Vec<_> = apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(review(&rows, &ids[..40].join(", "), true, false).len(), 40);
        assert!(review(&rows, &ids.join(", "), true, false).is_empty());
    }

    #[test]
    fn system_only_apps_match_catalog_aliases_and_keep_actual_ids() {
        let (products, rows) = software_rows(
            &[],
            &[
                installed("com.qq.QQ", "system"),
                installed("org.mozilla.firefox", "system"),
                installed("org.example.OutsideCatalog", "system"),
            ],
        );
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|row| row.system && !row.user));
        assert_eq!(rows[0].id, "com.qq.QQ");
        assert_eq!(rows[0].name_zh, "com.qq.QQ");
        assert_eq!(products.iter().filter(|row| row.system).count(), 2);
        assert!(
            products
                .iter()
                .any(|row| row.id == "com.tencent.QQ" && row.system)
        );
        assert!(
            !products
                .iter()
                .any(|row| row.id == "com.qq.QQmusic" && row.system)
        );
        assert_eq!(catalog::canon("com.qq.QQ"), "com.tencent.QQ");
    }

    #[test]
    fn two_locations_share_one_product_but_have_separate_action_targets() {
        let id = "com.google.Chrome";
        let (products, rows) = software_rows(&[installed(id, "user")], &[installed(id, "system")]);
        let chrome = products.iter().find(|row| row.id == id).unwrap();
        assert!(chrome.user && chrome.system);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].user && !rows[0].system);
        assert!(rows[1].system && !rows[1].user);
        let other = products
            .iter()
            .find(|row| row.id == "org.chromium.Chromium")
            .unwrap();
        assert!(!other.system && !other.user);
        assert!(inventory(flatpak::Status::Failed).is_none());
        assert!(inventory(flatpak::Status::Available(vec![])).is_some());
    }
}
