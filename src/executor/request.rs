//! GUI dispatch uses the same user-scoped implementations as the CLI. No shell
//! command, user-supplied path, or --apply switch is accepted from the UI.
use super::{Action, Toolbox, flatpak, preview_text, system};
use std::sync::atomic::AtomicBool;
use steamdeck_toolbox::{preferences, shortcuts};

pub(super) enum Request {
    Standard(Action),
    Desktop(Desktop),
    Admin(crate::admin_desktop::Operation),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Desktop {
    RegisterIcons,
    ImportPreferences,
    ParkLegacy,
    RestoreLegacy,
}

impl Request {
    pub(super) fn parse(op: &str, system: bool, target: &str) -> Result<Self, &'static str> {
        if crate::admin_desktop::Operation::is_admin(op) {
            return crate::admin_desktop::Operation::parse(op, system, target).map(Self::Admin);
        }
        let tool = match op {
            "toolbox-register-icons" => Desktop::RegisterIcons,
            "toolbox-import-preferences" => Desktop::ImportPreferences,
            "toolbox-legacy-park" => Desktop::ParkLegacy,
            "toolbox-legacy-restore" => Desktop::RestoreLegacy,
            _ => {
                let scope = if system {
                    flatpak::Scope::System
                } else {
                    flatpak::Scope::User
                };
                return Action::parse_desktop(op, scope, target).map(Self::Standard);
            }
        };
        if system || !target.is_empty() {
            return Err("Desktop settings are user-only and do not accept a path.");
        }
        Ok(Self::Desktop(tool))
    }

    pub(super) fn allowed(&self) -> bool {
        let arch = system::BuildArchitecture::current();
        match self {
            Self::Standard(action) => action.allowed_on(arch),
            Self::Admin(_) => arch.allows_platform_tools(),
            Self::Desktop(Desktop::ParkLegacy | Desktop::RestoreLegacy) => {
                arch.allows_platform_tools()
            }
            Self::Desktop(_) => true,
        }
    }

    pub(super) fn can_cancel(&self) -> bool {
        matches!(self, Self::Standard(action) if action.can_cancel())
    }

    pub(super) fn plan(&self, app: &Toolbox, english: bool) -> String {
        let (zh, en) = match self {
            Self::Standard(action) => return preview_text(app, action, english),
            Self::Admin(action) => return action.plan(english),
            Self::Desktop(Desktop::RegisterIcons) => (
                "为当前用户添加工具箱和 Clover 窗口图标。保留程序的当前位置，不覆盖其他文件。",
                "Register the Toolbox and Clover window icons for this user. Keep the executable at its current location. Conflicting files are not overwritten.",
            ),
            Self::Desktop(Desktop::ImportPreferences) => (
                "只导入旧版语言和主题，立即应用。\n\n来源：~/.config/steamdeck_toolbox/config.json\n\n如果新版设置已存在，不会覆盖。",
                "Import only the legacy language and theme and apply them immediately.\n\nSource: ~/.config/steamdeck_toolbox/config.json\n\nExisting Toolbox preferences are never overwritten.",
            ),
            Self::Desktop(Desktop::ParkLegacy) => (
                "将 ~/Desktop/Deck工具箱.desktop 移到同一目录的隐藏备份。只接受旧版工具箱的原始快捷方式，不运行或改动旧版程序。",
                "Move ~/Desktop/Deck工具箱.desktop to a hidden backup in the same folder. Only the original legacy shortcut is accepted; the old application is never run or changed.",
            ),
            Self::Desktop(Desktop::RestoreLegacy) => (
                "从隐藏备份恢复 ~/Desktop/Deck工具箱.desktop。不覆盖已有文件，不运行旧版程序。",
                "Restore ~/Desktop/Deck工具箱.desktop from its hidden backup. No existing file is overwritten and the old application is not run.",
            ),
        };
        if english { en } else { zh }.to_owned()
    }

    pub(super) fn execute(&self, cancel: &AtomicBool) -> Result<Option<String>, String> {
        match self {
            Self::Standard(action) => return action.execute(cancel),
            Self::Admin(action) => return action.execute(),
            Self::Desktop(Desktop::RegisterIcons) => {
                shortcuts::register_desktop_icons().map(|()| None)
            }
            Self::Desktop(Desktop::ImportPreferences) => preferences::import_legacy(true)
                .map(|prefs| Some(format!("{} · {}", prefs.language.id(), prefs.theme.id()))),
            Self::Desktop(tool) => {
                shortcuts::legacy_desktop(matches!(tool, Desktop::RestoreLegacy), true).map(Some)
            }
        }
        .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_requests_never_accept_scope_or_paths() {
        for op in [
            "toolbox-register-icons",
            "toolbox-import-preferences",
            "toolbox-legacy-park",
            "toolbox-legacy-restore",
        ] {
            assert!(matches!(
                Request::parse(op, false, ""),
                Ok(Request::Desktop(_))
            ));
            assert!(Request::parse(op, true, "").is_err());
            assert!(Request::parse(op, false, "/tmp/another-entry").is_err());
        }
    }
}
