//! The same outcome appears in the confirmation, completion notice and history.
//! This describes what a successful call actually did, not what the user might
//! subsequently do in Steam, a browser, or an administrator session.
use super::Toolbox;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Apply,
    Draft,
    Export,
    Guide,
    Launch,
    Steam,
    Check,
    Stage,
    Rehearse,
    Copy,
    BootProfile,
    SwapFile,
}

impl Effect {
    pub(crate) fn for_op(op: &str) -> Self {
        match op {
            "hosts-steam-draft"
            | "zram-export"
            | "clover-settings-draft"
            | "ntfs-draft"
            | "ntfs-rollback" => Self::Draft,
            "ntfs-windows-recovery"
            | "ubisoft-export-installer"
            | "epic-export-installer"
            | "battlenet-export-installer" => Self::Export,
            "vendor-guide" | "game-guide" => Self::Guide,
            "game-steam-install" => Self::Steam,
            "admin-zram-set"
            | "admin-zram-bootstrap"
            | "admin-zram-restore"
            | "admin-swap-arm"
            | "admin-cryo-stage" => Self::BootProfile,
            "admin-swap-prepare" | "admin-swap-prepare-btrfs" | "admin-swap-prepare-subvolume" => {
                Self::SwapFile
            }
            "deck-calibrate-sticks" | "deck-calibrate-triggers" => Self::Launch,
            "ntfs-check" | "ntfs-flags" | "ntfs-hibernation" => Self::Check,
            "lsfg-native-install"
            | "clover-upstream-candidate"
            | "clover-upstream-migrate"
            | "clover-upstream-migrate-display" => Self::Stage,
            _ if op.ends_with("-launch") => Self::Launch,
            _ if op.ends_with("-verify") => Self::Check,
            _ if op.ends_with("-stage") => Self::Stage,
            // These publish verified private files, unlike a VM rehearsal.
            "ntfs-image-boot-rehearse"
            | "ntfs-image-backup-boot-rehearse"
            | "ntfs-image-zeroed-primary-rehearse"
            | "ntfs-image-zeroed-backup-rehearse"
            | "esp-image-rehearse"
            | "clover-esp-rehearse"
            | "clover-rehearse" => Self::Copy,
            _ if op.ends_with("-rehearse") => Self::Rehearse,
            _ => Self::Apply,
        }
    }

    pub(crate) fn status(self, english: bool) -> &'static str {
        let (zh, en) = match self {
            Self::Apply => ("已完成", "Done"),
            Self::BootProfile => (
                "已更新开机配置，当前不变",
                "Boot settings saved, live settings unchanged",
            ),
            Self::SwapFile => ("已准备文件，未启用", "File prepared, not active"),
            Self::Draft => ("已生成草稿，未应用", "Draft saved, not applied"),
            Self::Export => ("已导出，未运行", "Exported, not run"),
            Self::Guide => ("已请求打开指南", "Guide requested"),
            Self::Launch => ("已请求启动", "Launch requested"),
            Self::Steam => (
                "已交给 Steam，安装待确认",
                "Sent to Steam, install unconfirmed",
            ),
            Self::Check => ("已检查，未改动", "Checked, no changes"),
            Self::Stage => ("已暂存，未启用", "Staged, not activated"),
            Self::Copy => ("已生成副本，未写入分区", "Copy saved, no partition writes"),
            Self::Rehearse => ("已完成演练，未应用", "Rehearsed, not applied"),
        };
        if english { en } else { zh }
    }

    pub(super) fn prepare(app: &Toolbox, op: &str) {
        let effect = Self::for_op(op);
        let (zh, en) = match effect {
            Self::Draft => ("仅生成草稿", "Save draft only"),
            Self::Export => ("仅导出文件", "Export only"),
            Self::Guide => ("打开指南", "Open guide"),
            Self::Launch => ("确认启动", "Launch"),
            Self::Steam => ("打开 Steam", "Continue in Steam"),
            Self::Check => ("开始检查", "Check"),
            Self::BootProfile | Self::SwapFile => ("确认并授权…", "Authorize…"),
            Self::Stage => ("仅暂存文件", "Stage only"),
            Self::Copy => ("生成副本", "Create copy"),
            Self::Rehearse => ("开始演练", "Rehearse"),
            Self::Apply => match op.strip_suffix("-flatpak").unwrap_or(op) {
                "compat-purge" | "shader-purge" | "asklink-purge" => {
                    ("确认永久删除", "Delete permanently")
                }
                "compat-backup" | "shader-backup" => ("确认备份", "Back up"),
                "uninstall" => ("确认卸载", "Uninstall"),
                "install" | "proton-offline" => ("确认安装", "Install"),
                base if base.ends_with("-restore") => ("确认恢复", "Restore"),
                base if base.ends_with("-install") => ("确认安装", "Install"),
                _ => ("确认执行", "Apply"),
            },
        };
        app.set_accept_zh(zh.into());
        app.set_accept_en(en.into());
        app.set_task_title_zh(crate::menus::title(op, false).into());
        app.set_task_title_en(crate::menus::title(op, true).into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_copies_are_not_vm_rehearsals_or_partition_writes() {
        for op in [
            "ntfs-image-boot-rehearse",
            "ntfs-image-backup-boot-rehearse",
            "ntfs-image-zeroed-primary-rehearse",
            "ntfs-image-zeroed-backup-rehearse",
            "esp-image-rehearse",
            "clover-esp-rehearse",
            "clover-rehearse",
        ] {
            let effect = Effect::for_op(op);
            assert_eq!(effect, Effect::Copy, "{op}");
            assert!(effect.status(false).contains("已生成副本，未写入分区"));
            assert!(effect.status(true).contains("no partition writes"));
        }
        assert_eq!(Effect::for_op("clover-release-rehearse"), Effect::Rehearse);
        assert_eq!(Effect::for_op("clover-primary-reinstall"), Effect::Apply);
        assert_eq!(Effect::for_op("esp-image-verify"), Effect::Check);
    }

    #[test]
    fn handoffs_and_exports_are_never_presented_as_applied_actions() {
        for (op, effect) in [
            ("game-steam-install", Effect::Steam),
            ("ubisoft-launch", Effect::Launch),
            ("vendor-guide", Effect::Guide),
            ("hosts-steam-draft", Effect::Draft),
            ("clover-settings-draft", Effect::Draft),
            ("zram-export", Effect::Draft),
            ("ntfs-windows-recovery", Effect::Export),
            ("epic-export-installer", Effect::Export),
            ("lsfg-native-install", Effect::Stage),
            ("asklink-stage", Effect::Stage),
            ("asklink-verify", Effect::Check),
            ("clover-release-rehearse", Effect::Rehearse),
        ] {
            assert_eq!(Effect::for_op(op), effect, "{op}");
            assert_ne!(effect.status(false), "已完成");
            assert_ne!(effect.status(true), "Done");
        }
        for op in [
            "game-install",
            "clover-settings-apply",
            "asklink-install",
            "catalog-install",
        ] {
            assert_eq!(Effect::for_op(op), Effect::Apply);
        }
    }
}
