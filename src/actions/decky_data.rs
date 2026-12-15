//! Desktop mapping for the existing Decky state CLI. Only receipts reach the
//! snapshot API. Service state, ownership and the manifest are checked there.
use crate::{
    clover::{self, DeckyMove},
    flatpak::Scope,
};
use std::{io, path::PathBuf};

#[derive(Debug, Clone)]
pub struct Request(Operation);

#[derive(Debug, Clone)]
enum Operation {
    Backup,
    Rehearse(String),
    Move {
        id: String,
        group: &'static str,
        op: DeckyMove,
    },
}

impl Request {
    pub(super) fn parse(op: &str, scope: Scope, target: &str) -> Result<Self, &'static str> {
        if !matches!(scope, Scope::User) {
            return Err("Decky data belongs to the current user only.");
        }
        let action = match op {
            "decky-state-backup" if target.is_empty() => Operation::Backup,
            "decky-state-rehearse" if clover::valid_decky_state_id(target) => {
                Operation::Rehearse(target.into())
            }
            "decky-state-restore" | "decky-state-park" | "decky-state-reapply" => {
                let (id, group) = target
                    .split_once(':')
                    .filter(|(id, _)| clover::valid_decky_state_id(id))
                    .ok_or("Use the original decky-state-ID and select a data folder.")?;
                let group = match group {
                    "settings" => "settings",
                    "data" => "data",
                    _ => return Err("Choose only settings or data."),
                };
                Operation::Move {
                    id: id.into(),
                    group,
                    op: match op {
                        "decky-state-park" => DeckyMove::Park,
                        "decky-state-reapply" => DeckyMove::Reapply,
                        _ => DeckyMove::Restore,
                    },
                }
            }
            _ => {
                return Err("Choose a Decky data operation. Use only the original decky-state-ID.");
            }
        };
        Ok(Self(action))
    }

    pub(super) fn describe(&self, en: bool) -> String {
        match &self.0 {
            Operation::Backup => if en {
                "Back up only ~/homebrew/settings and data to a new private folder in ~/.steamos-toolbox-drafts. Keep its decky-state-ID. Plugins and services are excluded."
            } else {
                "只备份 ~/homebrew 中的 settings 和 data，在 ~/.steamos-toolbox-drafts 下新建私有目录。请保留备份编号（decky-state-…）。不包含插件或服务。"
            }.into(),
            Operation::Rehearse(id) => if en {
                format!("Check {id} against its manifest and create a separate private rehearsal copy. No live data or services will change. Keep using the original backup ID.")
            } else {
                format!("按清单核验 {id}，另建私有演练副本。不修改现用数据或服务。恢复时仍使用原始备份编号。")
            },
            Operation::Move { id, group, op } => {
                let effect = match (op, en) {
                    (DeckyMove::Restore, true) => "Verify the backup and restore only the missing folder.",
                    (DeckyMove::Restore, false) => "核验备份后，只恢复缺失的目录。",
                    (DeckyMove::Park, true) => "Move only the unchanged folder restored from this backup back into its private storage.",
                    (DeckyMove::Park, false) => "仅将从此备份恢复且未被改动的目录移回私有目录。",
                    (DeckyMove::Reapply, true) => "Return the verified parked folder to the missing destination.",
                    (DeckyMove::Reapply, false) => "将核验过的已移出目录放回原位置，要求目标不存在。",
                };
                let limits = if en {
                    "The managed user service must be stopped and both legacy units absent. No overwrite or service start."
                } else {
                    "请先停止受管用户服务，旧用户和系统服务均须已移除。不覆盖现有数据，不启动服务。"
                };
                format!("{effect}\n\n{id} · ~/homebrew/{group}\n{limits}")
            }
        }
    }

    pub(super) fn execute(&self) -> io::Result<PathBuf> {
        match &self.0 {
            Operation::Backup => clover::decky_state_snapshot(None),
            Operation::Rehearse(id) => clover::decky_state_snapshot(Some(id)),
            Operation::Move { id, group, op } => clover::decky_state_restore(id, group, *op),
        }
    }
}
