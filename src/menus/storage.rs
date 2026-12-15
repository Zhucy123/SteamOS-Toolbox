//! Desktop forms for the guarded CLI operations. Building a review is
//! deliberately pure: never open an image, disk, or mount while typing.
use super::Entry;
use crate::{StorageReview, StorageRow, Toolbox, clover_target_available};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use steamdeck_toolbox::{actions::Action, flatpak::Scope};

// The second field is an input hint, never a default or a trusted identifier.
const BACKUPS: &[Entry] = &[
    (
        "clover-esp-backup",
        "/esp, /efi, /boot/efi, /boot",
        "完整 EFI 文件备份",
        "Back up all EFI files",
    ),
    (
        "clover-esp-verify",
        "/esp, /efi, /boot/efi, /boot",
        "校验挂载的 EFI",
        "Verify mounted EFI",
    ),
    (
        "clover-esp-rehearse",
        "esp-files-ID",
        "恢复 EFI 到新目录",
        "Restore EFI into a new folder",
    ),
    (
        "clover-backup",
        "/esp, /efi, /boot/efi, /boot",
        "备份 Clover",
        "Back up Clover",
    ),
    (
        "clover-rehearse",
        "clover-ID",
        "恢复 Clover 到新目录",
        "Restore Clover into a new folder",
    ),
];
const SOURCES: &[Entry] = &[
    (
        "clover-upstream-candidate",
        "/path/CloverV2-5176.zip",
        "准备官方整套文件",
        "Prepare full official tree",
    ),
    (
        "clover-upstream-migrate",
        "/path/CloverV2-5176.zip",
        "迁移菜单偏好",
        "Carry over menu settings",
    ),
    (
        "clover-upstream-migrate-display",
        "/path/CloverV2-5176.zip",
        "迁移菜单和分辨率",
        "Menu and resolution",
    ),
    (
        "clover-upstream-stage",
        "/path/CloverV2-5176.zip",
        "提取官方 UEFI 文件",
        "Extract official UEFI files",
    ),
    (
        "clover-release-stage",
        "/path/CLOVERX64.efi.zip",
        "保存 Clover 引导文件",
        "Stage official Clover loader",
    ),
    (
        "clover-release-verify",
        "clover-release-ID",
        "校验 Clover 文件",
        "Verify staged Clover",
    ),
    (
        "clover-release-rehearse",
        "clover-release-ID",
        "生成 Clover 演练文件",
        "Prepare isolated Clover VM",
    ),
];
const IMAGES: &[Entry] = &[
    (
        "esp-image-capture",
        "GPT PARTUUID",
        "只读备份 EFI 分区镜像",
        "Capture unmounted ESP (read-only)",
    ),
    (
        "esp-image-import",
        "/path/ESP.img",
        "导入 FAT32 镜像",
        "Import a FAT32 image",
    ),
    (
        "esp-image-verify",
        "esp-image-ID",
        "校验镜像",
        "Verify saved image",
    ),
    (
        "esp-image-rehearse",
        "esp-image-ID",
        "恢复到新镜像文件",
        "Restore to a new image file",
    ),
];
const FILES: &[Entry] = &[
    (
        "clover-install-new",
        "clover-release-ID",
        "首次安装引导文件和配置",
        "Install loader and minimal config",
    ),
    (
        "clover-install-rollback",
        "clover-install-ID",
        "撤销首次引导文件安装",
        "Undo loader installation",
    ),
    (
        "clover-restore-missing",
        "clover-ID",
        "恢复缺失的 Clover 目录",
        "Restore missing Clover folder",
    ),
    (
        "clover-restore-park",
        "clover-restore-ID",
        "移出本次恢复的目录",
        "Park restored Clover folder",
    ),
    (
        "clover-loader-update",
        "clover-release-ID",
        "引导文件从 5175 更新到 5176",
        "Update loader 5175 to 5176",
    ),
    (
        "clover-loader-rollback",
        "clover-loader-ID",
        "回退引导文件到 5175",
        "Revert loader to 5175",
    ),
];
const SECONDARY: &[Entry] = &[
    (
        "clover-vendor-install-new",
        "clover-vendor-ID",
        "首次整套安装",
        "First full install",
    ),
    (
        "clover-vendor-install-park",
        "clover-vinstall-ID",
        "撤回首次安装",
        "Park initial install",
    ),
    (
        "clover-tree-replace",
        "clover-ID / clover-vendor-ID",
        "替换 Clover 目录",
        "Replace Clover folder",
    ),
    (
        "clover-tree-rollback",
        "clover-tree-ID",
        "恢复旧目录（原挂载）",
        "Roll back on original mount",
    ),
    (
        "clover-tree-recover",
        "clover-tree-ID",
        "重挂载后恢复旧目录",
        "Recover after remount",
    ),
];
const PRIMARY: &[Entry] = &[
    (
        "clover-primary-reinstall",
        "clover-vendor-ID",
        "重装主分区 Clover",
        "Reinstall primary Clover",
    ),
    (
        "clover-primary-rollback",
        "clover-primary-ID",
        "回退主分区 Clover",
        "Roll back primary Clover",
    ),
];

const GROUPS: [&[Entry]; 6] = [BACKUPS, SOURCES, IMAGES, FILES, SECONDARY, PRIMARY];
const FILES_GROUP: usize = 3;
const SECONDARY_GROUP: usize = 4;
const PRIMARY_GROUP: usize = 5;

fn extra(op: &str) -> &'static str {
    match op {
        "clover-esp-verify"
        | "clover-install-new"
        | "clover-restore-missing"
        | "clover-loader-update"
        | "clover-vendor-install-new"
        | "clover-tree-replace"
        | "clover-primary-reinstall" => "esp-files-ID",
        "clover-upstream-migrate" | "clover-upstream-migrate-display" => "clover-ID",
        "esp-image-capture" => "FAT UUID (ABCD-1234)",
        _ => "",
    }
}

fn group(op: &str) -> Option<usize> {
    GROUPS
        .iter()
        .position(|rows| rows.iter().any(|entry| entry.0 == op))
}

pub(super) fn title(op: &str) -> Option<(&'static str, &'static str)> {
    GROUPS
        .into_iter()
        .flatten()
        .find(|entry| entry.0 == op)
        .map(|e| (e.2, e.3))
}

pub(crate) fn is_live(op: &str) -> bool {
    group(op).is_some_and(|g| g >= FILES_GROUP)
}

fn rows(group: i32, en: bool) -> ModelRc<StorageRow> {
    let rows = usize::try_from(group)
        .ok()
        .and_then(|i| GROUPS.get(i))
        .copied()
        .unwrap_or_default();
    ModelRc::new(VecModel::from(
        rows.iter()
            .map(|&(op, first, zh, english)| StorageRow {
                op: op.into(),
                first: first.into(),
                second: extra(op).into(),
                label: if en { english } else { zh }.into(),
            })
            .collect::<Vec<_>>(),
    ))
}

fn ntfs_copy(op: &str) -> bool {
    op.starts_with("ntfs-image-") && super::is_ntfs_repair(op)
}

// The only compound picker value is mount|PARTUUID from verified primary
// discovery. Never accept a delimiter typed into an individual input field.
fn target(op: &str, mount: &str, first: &str, second: &str) -> Option<String> {
    let check = |s: &str| {
        s.trim() == s && s.len() < 4096 && !s.chars().any(|c| {
            c.is_control() || matches!(c, '|' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
    };
    if first.is_empty() || !check(first) || !check(second) {
        return None;
    }
    let mut pieces = Vec::new();
    let paired = if ntfs_copy(op) {
        if !mount.is_empty() || first == "0000000000000000" {
            return None;
        }
        true
    } else {
        match group(op)? {
            PRIMARY_GROUP => {
                let (path, id) = mount.split_once('|')?;
                if !check(path) || !check(id) {
                    return None;
                }
                pieces.extend([path, id]);
            }
            FILES_GROUP | SECONDARY_GROUP if check(mount) && !mount.is_empty() => {
                pieces.push(mount)
            }
            0..=2 if mount.is_empty() => (),
            _ => return None,
        }
        !extra(op).is_empty()
    };
    if paired == second.is_empty() {
        return None;
    }
    pieces.push(first);
    if paired {
        pieces.push(second);
    }
    let value = pieces.join("|");
    Action::parse(op, Scope::User, &value).ok()?;
    Some(value)
}

pub(super) fn bind(app: &Toolbox) {
    let ui = app.global::<StorageReview>();
    ui.on_rows(rows);
    ui.on_primary_matches(|selected, entry| {
        selected
            .split_once('|')
            .is_some_and(|(_, id)| id.len() == 36 && id.eq_ignore_ascii_case(&entry))
    });
    ui.on_labels(|rows| {
        ModelRc::new(VecModel::from(
            rows.iter().map(|row| row.label).collect::<Vec<_>>(),
        ))
    });
    ui.on_ntfs_copy(|op| ntfs_copy(&op));
    ui.on_target(|op, mount, first, second| {
        target(&op, &mount, &first, &second)
            .unwrap_or_default()
            .into()
    });
}

/// The desktop may not create a pending live request from stale page data,
/// a different mount, or a different primary PARTUUID. Apply still rechecks
/// the filesystem, firmware and receipt independently of this advisory list.
pub(crate) fn storage_allowed(app: &Toolbox, op: &str, system: bool, target: &str) -> bool {
    if !is_live(op) {
        return true;
    }
    if system
        || app.get_limited_architecture()
        || app.get_page() != 7
        || target.trim() != target
        || Action::parse(op, Scope::User, target).is_err()
    {
        return false;
    }
    match group(op) {
        Some(FILES_GROUP) => clover_target_available(7, &app.get_clover_install_mounts(), target),
        Some(SECONDARY_GROUP) => {
            clover_target_available(7, &app.get_clover_vendor_mounts(), target)
        }
        Some(PRIMARY_GROUP) => app.get_clover_primary_targets().iter().any(|row| {
            row.starts_with('/')
                && row.contains('|')
                && target
                    .strip_prefix(row.as_str())
                    .is_some_and(|rest| rest.starts_with('|'))
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::{
        SharedString,
        platform::{
            Platform, PlatformError, WindowAdapter, set_platform,
            software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        },
    };
    use std::rc::Rc;
    const GUID: &str = "aaaaaaaa-1111-2222-3333-444444444444";

    struct Headless(Rc<MinimalSoftwareWindow>);
    impl Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.0.clone())
        }
    }

    fn setup() -> Toolbox {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let app = crate::menus::create().unwrap();
        crate::executor::bind(&app, crate::refresh::Refresh::default(), Default::default());
        app.set_page(7);
        let mount = |path: &str| {
            ModelRc::new(VecModel::from(vec![
                SharedString::from("[ EFI ]"),
                path.into(),
            ]))
        };
        app.set_clover_install_mounts(mount("/esp"));
        app.set_clover_vendor_mounts(mount("/efi"));
        app.set_clover_primary_targets(mount(&format!("/esp|{GUID}")));
        app
    }

    fn example(hint: &str) -> String {
        match hint {
            "/esp, /efi, /boot/efi, /boot" => "/esp".into(),
            "GPT PARTUUID" => GUID.into(),
            "FAT UUID (ABCD-1234)" => "ABCD-1234".into(),
            "clover-ID / clover-vendor-ID" => "clover-Abc123".into(),
            _ => hint.replace("-ID", "-Abc123"),
        }
    }

    #[test]
    fn every_storage_form_builds_a_user_only_review_without_running_it() {
        let app = setup();
        let review = app.global::<StorageReview>();
        assert!(!review.invoke_primary_matches(format!("/esp|{GUID}").into(), "".into()));
        assert!(!review.invoke_primary_matches(
            format!("/esp|{GUID}").into(),
            GUID.replace("aaaa", "bbbb").into()
        ));
        assert!(review.invoke_primary_matches(
            format!("/esp|{GUID}").into(),
            GUID.to_ascii_uppercase().into()
        ));
        for english in [false, true] {
            app.set_english(english);
            let mut seen = std::collections::HashSet::new();
            for group in 0..6 {
                app.set_page(if group < 3 { 4 } else { 7 });
                app.set_system_group(2);
                let rows = review.invoke_rows(group, english);
                let labels = review.invoke_labels(rows.clone());
                assert_eq!(rows.row_count(), labels.row_count());
                for (i, row) in rows.iter().enumerate() {
                    let op = row.op.as_str();
                    assert!(seen.insert(op.to_string()));
                    assert_eq!(labels.row_data(i).unwrap(), row.label);
                    assert_eq!(crate::menus::title(op, english), row.label.as_str());
                    let selection = match group {
                        3 => "/esp".into(),
                        4 => "/efi".into(),
                        5 => format!("/esp|{GUID}"),
                        _ => String::new(),
                    };
                    let first = example(&row.first);
                    let second = example(&row.second);
                    let value = review.invoke_target(
                        row.op.clone(),
                        selection.into(),
                        first.as_str().into(),
                        second.as_str().into(),
                    );
                    assert!(!value.is_empty(), "{op}");
                    assert!(Action::parse(op, Scope::System, &value).is_err());
                    assert!(storage_allowed(&app, op, false, &value));
                    app.invoke_preview(row.op.clone(), false, value.clone());
                    assert!(app.get_confirming(), "{op}");
                    if group >= 3 {
                        for text in [app.get_notice_en(), app.get_notice_zh()] {
                            for input in value.split('|') {
                                assert!(text.contains(input), "{op}: {input} missing from {text}");
                            }
                        }
                    }
                    app.invoke_reject();
                    assert!(!app.get_confirming());
                    assert!(!app.get_operation_running());
                }
            }
            assert_eq!(seen.len(), 29);
            app.set_page(4);
            app.set_system_group(3);
            let mut count = 0;
            for item in app.get_disk_choices().iter() {
                if !review.invoke_ntfs_copy(item.op.clone()) {
                    continue;
                }
                count += 1;
                let value = review.invoke_target(
                    item.op.clone(),
                    "".into(),
                    "0123456789ABCDEF".into(),
                    "/tmp/offline copy.img".into(),
                );
                assert_eq!(value, "0123456789ABCDEF|/tmp/offline copy.img");
                app.invoke_preview(item.op, false, value);
                assert!(app.get_confirming());
                assert!(app.get_notice_en().contains("/tmp/offline copy.img"));
                assert!(app.get_notice_zh().contains("0123456789ABCDEF"));
                app.invoke_reject();
            }
            assert_eq!(count, 4);
        }
    }

    #[test]
    fn stale_mount_wrong_primary_id_or_system_scope_cannot_reach_confirmation() {
        let app = setup();
        for (op, good) in [
            (
                "clover-install-new",
                "/esp|clover-release-Abc123|esp-files-Def456".to_owned(),
            ),
            (
                "clover-tree-replace",
                "/efi|clover-vendor-Abc123|esp-files-Def456".to_owned(),
            ),
            (
                "clover-primary-rollback",
                format!("/esp|{GUID}|clover-primary-Abc123"),
            ),
        ] {
            let denied = |value: &str, system: bool| {
                assert!(!storage_allowed(&app, op, system, value), "{op}");
                app.invoke_preview(op.into(), system, value.into());
                assert!(!app.get_confirming(), "{op} {value}");
            };
            denied(&good, true);
            app.set_page(4);
            denied(&good, false);
            app.set_page(7);
            app.set_limited_architecture(true);
            denied(&good, false);
            app.set_limited_architecture(false);
            denied(
                &good.replace(good.split('|').next().unwrap(), "/boot"),
                false,
            );
            if op == "clover-primary-rollback" {
                denied(&good.replace("aaaaaaaa", "bbbbbbbb"), false);
            }
            assert!(storage_allowed(&app, op, false, &good));
        }
    }

    #[test]
    fn form_does_not_smuggle_a_second_field_or_keep_a_hidden_target() {
        assert!(
            target(
                "clover-install-new",
                "/esp",
                "clover-release-Abc123|esp-files-Def456",
                ""
            )
            .is_none()
        );
        assert!(target("clover-install-new", "/esp", "clover-release-Abc123", "").is_none());
        assert!(
            target(
                "clover-install-rollback",
                "/esp",
                "clover-install-Abc123",
                "esp-files-Def456"
            )
            .is_none()
        );
        assert!(
            target(
                "clover-primary-rollback",
                "/esp",
                "clover-primary-Abc123",
                ""
            )
            .is_none()
        );
        assert!(target("esp-image-import", "/esp", "/tmp/file.img", "").is_none());
        assert!(target("esp-image-import", "", "/tmp/file.img ", "").is_none());
        assert!(target("esp-image-import", "", "/tmp/file.img\u{202e}", "").is_none());
        assert!(target("esp-image-capture", "", &format!("{GUID}|ABCD-1234"), "").is_none());
        assert!(
            target(
                "ntfs-image-boot-rehearse",
                "/dev/sda1",
                "0123456789ABCDEF",
                "/tmp/file.img"
            )
            .is_none()
        );
        assert!(
            target(
                "ntfs-image-boot-rehearse",
                "",
                "0000000000000000",
                "/tmp/file.img"
            )
            .is_none()
        );
        assert!(
            target(
                "ntfs-image-boot-rehearse",
                "",
                "0123456789ABCDEF",
                "/dev/file.img"
            )
            .is_none()
        );
        assert!(target("unknown", "", "some input", "").is_none());
    }
}
