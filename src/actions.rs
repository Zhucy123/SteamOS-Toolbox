use crate::{
    asklink, clover, decky, decky_service, decky_store, device_tools,
    flatpak::{self, Scope},
    gaming, hosts, launchers, legacy_anydesk, lsfg, lsfg_native, maintenance, ntfs, ntfs_image,
    ntfs_persistent, ntfs_session, proton, remote_desktop, shortcuts, vendor_guides, watt, zram,
    zram_runtime,
};
use std::sync::atomic::AtomicBool;

mod decky_data;

#[derive(Debug, Clone)]
pub enum Action {
    Flathub(Scope),
    Mirror(Scope, flatpak::Mirror),
    Install(Scope, Vec<String>),
    CatalogInstall(Scope, Vec<String>),
    OnlineInstall(Scope, String),
    FlatpakLaunch(Scope, String),
    Shortcut(Scope, String),
    CloverSettingsShortcut,
    ToolboxShortcut,
    Uninstall(Scope, Vec<String>),
    Update(Scope),
    ProtonInstall(proton::SteamTarget, String),
    ProtonOffline(proton::SteamTarget, proton::OfflineRequest),
    ProtonXzInstall(proton::SteamTarget, proton::XzFamily, String),
    ProtonRemove(proton::SteamTarget, String),
    ProtonExternal(proton::SteamTarget, proton::ExternalRequest),
    SteamCache(maintenance::Request),
    ClientRecovery(crate::client_recovery::Request),
    Gaming(gaming::Request),
    VendorGuide(vendor_guides::Guide),
    ZramDraft(zram::Profile),
    ZramRuntime(zram_runtime::Request),
    Calibration(device_tools::Calibration),
    HostsDraft,
    Lsfg(lsfg::Request),
    NativeLsfg(lsfg_native::Request),
    RemoteDesktop(remote_desktop::Request),
    LegacyAnyDesk(legacy_anydesk::Request),
    AskLinkStage(Option<std::path::PathBuf>),
    AskLinkSetup(Option<std::path::PathBuf>),
    AskLink(asklink::Request),
    Watt(watt::Request, Option<std::path::PathBuf>),
    NtfsDraft(ntfs::Selection),
    Recovery(crate::ntfs_recovery::Recovery),
    NtfsImage(ntfs_image::Request),
    NtfsRollback(ntfs::Rollback),
    NtfsSession(ntfs_session::Request),
    NtfsPersistent(ntfs_persistent::Request),
    Clover(clover::Request),
    Decky(decky::Request),
    DeckyStore(decky_store::Request),
    DeckyData(decky_data::Request),
    DeckyService(decky_service::Operation),
    LegacyDeckyUser(crate::decky_retirement::user::Change),
    Launcher(launchers::Request),
}

impl Action {
    /// The CLI keeps its dedicated --decky-state-* grammar and no new --action aliases.
    pub fn parse_desktop(op: &str, scope: Scope, target: &str) -> Result<Self, &'static str> {
        if op.starts_with("decky-state-") {
            return decky_data::Request::parse(op, scope, target).map(Self::DeckyData);
        }
        Self::parse(op, scope, target)
    }

    pub fn parse(op: &str, scope: Scope, target: &str) -> Result<Self, &'static str> {
        let target = target.trim();
        let (proton_op, steam_target) = if let Some(raw) = op.strip_suffix("-flatpak") {
            (raw, proton::SteamTarget::Flatpak)
        } else {
            (op, proton::SteamTarget::Native)
        };
        if matches!(
            proton_op,
            "proton-external-park" | "proton-external-restore"
        ) {
            if !matches!(scope, Scope::User) {
                return Err("Proton compatibility tools are per-user, not system-wide.");
            }
            return proton::ExternalRequest::parse(target, proton_op.ends_with("-restore"))
                .map(|request| Self::ProtonExternal(steam_target, request));
        }
        if proton_op == "proton-offline" {
            if !matches!(scope, Scope::User) {
                return Err("Proton compatibility tools are per-user, not system-wide.");
            }
            return proton::OfflineRequest::parse(target)
                .map(|request| Self::ProtonOffline(steam_target, request));
        }
        if matches!(
            proton_op,
            "ge-install"
                | "ge-remove"
                | "cachy-install"
                | "cachy-remove"
                | "dw-install"
                | "dw-remove"
        ) {
            if !matches!(scope, Scope::User) {
                return Err("Proton compatibility tools are per-user, not system-wide.");
            }
            let installing = proton_op.ends_with("-install");
            let tag = if target.is_empty() && installing {
                "latest"
            } else {
                target
            };
            let family = match proton_op.split_once('-').map(|(f, _)| f) {
                Some("cachy") => Some(proton::XzFamily::Cachy),
                Some("dw") => Some(proton::XzFamily::Dw),
                _ => None,
            };
            let known = family.map_or_else(|| proton::valid_ge_tag(tag), |f| f.valid_tag(tag));
            if !(known || installing && tag == "latest") {
                return Err("Use an exact stable tag for the selected Proton family.");
            }
            return Ok(if !installing {
                Self::ProtonRemove(steam_target, tag.into())
            } else if let Some(family) = family {
                Self::ProtonXzInstall(steam_target, family, tag.into())
            } else {
                Self::ProtonInstall(steam_target, tag.into())
            });
        }
        match op {
            "flathub" if target.is_empty() => Ok(Self::Flathub(scope)),
            "flathub-mirror" => flatpak::mirror(target).map(|m| Self::Mirror(scope, m)),
            "flatpak-launch" if flatpak::valid_app(target) => {
                Ok(Self::FlatpakLaunch(scope, target.into()))
            }
            "flatpak-launch" => Err("Choose one installed Flatpak application ID."),
            "online-install" | "flatpak-shortcut" if flatpak::valid_app(target) => {
                Ok(if op == "online-install" {
                    Self::OnlineInstall(scope, target.into())
                } else {
                    Self::Shortcut(scope, target.into())
                })
            }
            "clover-settings-shortcut" if target.is_empty() && matches!(scope, Scope::User) => {
                Ok(Self::CloverSettingsShortcut)
            }
            "clover-settings-shortcut" => {
                Err("The Clover settings shortcut only supports user scope and takes no target.")
            }
            "toolbox-desktop-shortcut" if target.is_empty() && matches!(scope, Scope::User) => {
                Ok(Self::ToolboxShortcut)
            }
            "toolbox-desktop-shortcut" => {
                Err("The Toolbox shortcut only supports user scope and takes no target.")
            }
            "catalog-install" => {
                flatpak::app_ids(target).map(|ids| Self::CatalogInstall(scope, ids))
            }
            "install" => flatpak::app_ids(target).map(|ids| Self::Install(scope, ids)),
            "uninstall" => flatpak::app_ids(target).map(|ids| Self::Uninstall(scope, ids)),
            "update" if target.is_empty() => Ok(Self::Update(scope)),
            "game-install" | "game-launch" | "game-guide" if matches!(scope, Scope::User) => {
                gaming::Request::parse(op, target).map(Self::Gaming)
            }
            "game-install" | "game-launch" | "game-guide" => {
                Err("Gaming handoffs do not support --system.")
            }
            "vendor-guide" if matches!(scope, Scope::User) => {
                vendor_guides::Guide::parse(target).map(Self::VendorGuide)
            }
            "vendor-guide" => Err("Publisher guides only support the current desktop user."),
            "deck-calibrate-sticks" | "deck-calibrate-triggers"
                if matches!(scope, Scope::User) && target.is_empty() =>
            {
                device_tools::Calibration::parse(op).map(Self::Calibration)
            }
            "asklink-verify" | "asklink-park" | "asklink-restore" | "asklink-install"
            | "asklink-launch" | "asklink-remove" | "asklink-purge" | "asklink-uninstall"
            | "asklink-reinstall" => {
                if !matches!(scope, Scope::User) || !target.is_empty() {
                    return Err("AskLink stage management is user-only and accepts no target.");
                }
                Ok(Self::AskLink(match op {
                    "asklink-verify" => asklink::Request::Verify,
                    "asklink-park" => asklink::Request::Park,
                    "asklink-install" => asklink::Request::Install,
                    "asklink-uninstall" => asklink::Request::Uninstall,
                    "asklink-reinstall" => asklink::Request::Reinstall,
                    "asklink-launch" => asklink::Request::Launch,
                    "asklink-remove" => asklink::Request::Remove,
                    "asklink-purge" => asklink::Request::Purge,
                    _ => asklink::Request::Restore,
                }))
            }
            "asklink-stage" | "asklink-setup" if matches!(scope, Scope::User) => {
                let path = std::path::Path::new(target);
                if !target.is_empty()
                    && (!path.is_absolute() || target.chars().any(char::is_control))
                {
                    return Err("Use an absolute path to the pinned AskLink package.");
                }
                let local = (!target.is_empty()).then(|| path.to_owned());
                Ok(if op == "asklink-stage" {
                    Self::AskLinkStage(local)
                } else {
                    Self::AskLinkSetup(local)
                })
            }
            "asklink-stage" | "asklink-setup" => Err("AskLink only supports the current user."),
            "anydesk-legacy-park" | "anydesk-legacy-restore" => {
                if !matches!(scope, Scope::User) || !target.is_empty() {
                    return Err(
                        "Legacy AnyDesk only supports the current user; no target is accepted.",
                    );
                }
                Ok(Self::LegacyAnyDesk(if op == "anydesk-legacy-park" {
                    legacy_anydesk::Request::Park
                } else {
                    legacy_anydesk::Request::Restore
                }))
            }
            "krdc-install" | "krdc-launch" | "krdc-update" | "krdc-remove" | "anydesk-install"
            | "anydesk-launch" | "anydesk-update" | "anydesk-remove" => {
                if !matches!(scope, Scope::User) || !target.is_empty() {
                    return Err("Desktop clients are user-only and accept no host or file.");
                }
                remote_desktop::Request::parse(op).map(Self::RemoteDesktop)
            }
            "watt-install"
            | "watt-launch"
            | "watt-remove"
            | "watt-restore"
            | "watt-desktop-shortcut"
            | "watt-desktop-remove"
                if matches!(scope, Scope::User) =>
            {
                let request = watt::Request::parse(op)?;
                let file = std::path::Path::new(target);
                if target.is_empty() {
                    Ok(Self::Watt(request, None))
                } else if request == watt::Request::Install
                    && file.is_absolute()
                    && file.extension().is_some_and(|ext| ext == "tgz")
                {
                    Ok(Self::Watt(request, Some(file.into())))
                } else {
                    Err("Only Watt install accepts an optional absolute path to the official .tgz.")
                }
            }
            "watt-install"
            | "watt-launch"
            | "watt-remove"
            | "watt-restore"
            | "watt-desktop-shortcut"
            | "watt-desktop-remove" => {
                Err("Watt Toolkit is managed only for the current desktop user.")
            }
            "lsfg-native-install" | "lsfg-native-remove" | "lsfg-native-restore"
                if matches!(scope, Scope::User) && target.is_empty() =>
            {
                lsfg_native::Request::parse(op).map(Self::NativeLsfg)
            }
            "lsfg-native-install" | "lsfg-native-remove" | "lsfg-native-restore" => {
                Err("Native LSFG-VK is a private user action with no target.")
            }
            "lsfg-flatpak-install" | "lsfg-flatpak-remove" if matches!(scope, Scope::User) => {
                lsfg::Request::parse(op, target).map(Self::Lsfg)
            }
            "lsfg-flatpak-install" | "lsfg-flatpak-remove" => {
                Err("LSFG-VK is managed only for user-installed Flatpak Steam.")
            }
            "hosts-steam-draft" if matches!(scope, Scope::User) && target.is_empty() => {
                Ok(Self::HostsDraft)
            }
            "deck-calibrate-sticks" | "deck-calibrate-triggers" | "hosts-steam-draft" => {
                Err("Use the desktop user with no target.")
            }
            "zram-pause" | "zram-resume" if matches!(scope, Scope::User) => {
                zram_runtime::Request::parse(op, target).map(Self::ZramRuntime)
            }
            "zram-pause" | "zram-resume" => {
                Err("ZRAM runtime changes start from the desktop user, not system scope.")
            }
            "zram-export" if matches!(scope, Scope::User) => {
                zram::Profile::parse(target).map(Self::ZramDraft)
            }
            "zram-export" => Err("ZRAM draft export only writes to the current user's home."),
            "ntfs-register-ro" | "ntfs-unregister" if matches!(scope, Scope::User) => {
                ntfs_persistent::Request::parse(op, target).map(Self::NtfsPersistent)
            }
            "ntfs-register-ro" | "ntfs-unregister" => Err(
                "Use the normal desktop user; UDisks requests system authorization for the exact change.",
            ),
            "ntfs-windows-recovery" if matches!(scope, Scope::User) => {
                crate::ntfs_recovery::Recovery::parse(target).map(Self::Recovery)
            }
            "ntfs-windows-recovery" => Err("Recovery export is user-only."),
            "ntfs-mount-ro" | "ntfs-unmount" | "ntfs-check" | "ntfs-flags" | "ntfs-hibernation"
            | "ntfs-boot-capture"
                if matches!(scope, Scope::User) =>
            {
                ntfs_session::Request::parse(op, target).map(Self::NtfsSession)
            }
            "ntfs-mount-ro" | "ntfs-unmount" | "ntfs-check" | "ntfs-flags" | "ntfs-hibernation"
            | "ntfs-boot-capture" => Err("NTFS session actions do not support --system."),
            "ntfs-image-boot-rehearse"
            | "ntfs-image-backup-boot-rehearse"
            | "ntfs-image-zeroed-primary-rehearse"
            | "ntfs-image-zeroed-backup-rehearse"
                if matches!(scope, Scope::User) =>
            {
                ntfs_image::Request::parse(op, target).map(Self::NtfsImage)
            }
            "ntfs-image-boot-rehearse"
            | "ntfs-image-backup-boot-rehearse"
            | "ntfs-image-zeroed-primary-rehearse"
            | "ntfs-image-zeroed-backup-rehearse" => {
                Err("NTFS image rehearsal is a regular-user operation.")
            }
            "ntfs-draft" if matches!(scope, Scope::User) => {
                ntfs::Selection::parse(target).map(Self::NtfsDraft)
            }
            "ntfs-rollback" if matches!(scope, Scope::User) => {
                ntfs::Rollback::parse(target).map(Self::NtfsRollback)
            }
            "ntfs-draft" | "ntfs-rollback" => Err("NTFS drafting only works on user-owned copies."),
            "clover-backup"
            | "clover-rehearse"
            | "clover-esp-backup"
            | "clover-esp-rehearse"
            | "clover-esp-verify"
            | "esp-image-capture"
            | "esp-image-import"
            | "esp-image-verify"
            | "esp-image-rehearse"
            | "clover-upstream-migrate"
            | "clover-upstream-migrate-display"
            | "clover-upstream-candidate"
            | "clover-upstream-stage"
            | "clover-release-stage"
            | "clover-release-verify"
            | "clover-release-rehearse"
            | "clover-install-new"
            | "clover-vendor-install-new"
            | "clover-vendor-install-park"
            | "clover-restore-missing"
            | "clover-restore-park"
            | "clover-install-rollback"
            | "clover-primary-reinstall"
            | "clover-primary-rollback"
            | "clover-tree-replace"
            | "clover-tree-rollback"
            | "clover-tree-recover"
            | "clover-loader-update"
            | "clover-loader-rollback"
            | "clover-settings-draft"
            | "clover-settings-apply"
            | "clover-settings-rollback"
                if matches!(scope, Scope::User) =>
            {
                clover::Request::parse(op, target).map(Self::Clover)
            }
            "clover-backup"
            | "clover-rehearse"
            | "clover-esp-backup"
            | "clover-esp-rehearse"
            | "clover-esp-verify"
            | "esp-image-capture"
            | "esp-image-import"
            | "esp-image-verify"
            | "esp-image-rehearse"
            | "clover-upstream-migrate"
            | "clover-upstream-migrate-display"
            | "clover-upstream-candidate"
            | "clover-upstream-stage"
            | "clover-release-stage"
            | "clover-release-verify"
            | "clover-release-rehearse"
            | "clover-install-new"
            | "clover-vendor-install-new"
            | "clover-vendor-install-park"
            | "clover-restore-missing"
            | "clover-restore-park"
            | "clover-install-rollback"
            | "clover-primary-reinstall"
            | "clover-primary-rollback"
            | "clover-tree-replace"
            | "clover-tree-rollback"
            | "clover-tree-recover"
            | "clover-loader-update"
            | "clover-loader-rollback"
            | "clover-settings-draft"
            | "clover-settings-apply"
            | "clover-settings-rollback" => {
                Err("Clover operations require the normal user and do not support --system.")
            }
            "decky-plugin-install"
            | "decky-plugin-update"
            | "decky-plugin-remove"
            | "decky-vendor-install"
            | "decky-vendor-update"
            | "decky-plugin-restore"
                if matches!(scope, Scope::User) =>
            {
                decky::Request::parse(op, target).map(Self::Decky)
            }
            "decky-plugin-install"
            | "decky-plugin-update"
            | "decky-plugin-remove"
            | "decky-vendor-install"
            | "decky-vendor-update"
            | "decky-plugin-restore" => {
                Err("Decky plugin operations only use a user-owned installation.")
            }
            "decky-store-install" | "decky-store-update" if matches!(scope, Scope::User) => {
                decky_store::Request::parse(op, target).map(Self::DeckyStore)
            }
            "decky-store-install" | "decky-store-update" => {
                Err("Only user-owned Decky installations are supported.")
            }
            "decky-user-park" | "decky-user-restore" => {
                use crate::decky_retirement::user::Change;
                if !matches!(scope, Scope::User) || !target.is_empty() {
                    return Err("Legacy Decky service files are user-only and accept no target.");
                }
                Ok(Self::LegacyDeckyUser(if op == "decky-user-park" {
                    Change::Park
                } else {
                    Change::Restore
                }))
            }
            "decky-service-install"
            | "decky-service-install-stopped"
            | "decky-service-update"
            | "decky-service-rollback-update"
            | "decky-service-activate"
            | "decky-service-remove"
            | "decky-service-start"
            | "decky-service-stop"
                if matches!(scope, Scope::User) && target.is_empty() =>
            {
                decky_service::Operation::parse(op).map(Self::DeckyService)
            }
            "decky-service-install"
            | "decky-service-install-stopped"
            | "decky-service-update"
            | "decky-service-rollback-update"
            | "decky-service-activate"
            | "decky-service-remove"
            | "decky-service-start"
            | "decky-service-stop" => {
                Err("This Decky service action has no target and uses the current user only.")
            }
            action
                if action.starts_with("ubisoft-")
                    || action.starts_with("epic-")
                    || action.starts_with("battlenet-") =>
            {
                if !matches!(scope, Scope::User) || !target.is_empty() {
                    return Err("Launcher actions use the current user and take no target.");
                }
                launchers::Request::parse(action).map(Self::Launcher)
            }
            action
                if action.starts_with("steam-cache-")
                    || action.starts_with("steam-config-")
                    || action.starts_with("gamescope-") =>
            {
                if !matches!(scope, Scope::User) || !target.is_empty() {
                    return Err("Client recovery uses fixed locations for the current user only.");
                }
                crate::client_recovery::Request::parse(action).map(Self::ClientRecovery)
            }
            "shader-backup" | "shader-restore" | "shader-purge" | "compat-backup"
            | "compat-restore" | "compat-purge" => {
                if !matches!(scope, Scope::User) {
                    return Err(
                        "Steam cache maintenance only acts on the current user's libraries.",
                    );
                }
                maintenance::Request::parse(op, target).map(Self::SteamCache)
            }
            _ => Err("Invalid action or target; choose an exact app ID or GE-Proton tag."),
        }
    }

    /// Non-x86 builds start with an explicit allowlist. Unsupported actions
    /// cannot execute even if a caller bypasses the desktop controls.
    pub fn allowed_on(&self, architecture: crate::system::BuildArchitecture) -> bool {
        architecture.allows_platform_tools()
            || matches!(
                self,
                Self::Flathub(_)
                    | Self::Mirror(_, _)
                    | Self::Install(_, _)
                    | Self::CatalogInstall(_, _)
                    | Self::OnlineInstall(_, _)
                    | Self::FlatpakLaunch(_, _)
                    | Self::Shortcut(_, _)
                    | Self::ToolboxShortcut
                    | Self::Uninstall(_, _)
                    | Self::Update(_)
                    | Self::VendorGuide(_)
            )
    }

    pub fn can_cancel(&self) -> bool {
        if let Self::RemoteDesktop(request) = self {
            return request.can_cancel();
        }
        matches!(
            self,
            Self::Install(..)
                | Self::OnlineInstall(..)
                | Self::CatalogInstall(..)
                | Self::Uninstall(..)
                | Self::Update(..)
                | Self::ProtonInstall(_, _)
                | Self::ProtonXzInstall(_, _, _)
                | Self::ProtonOffline(_, _)
                | Self::AskLinkSetup(_)
                | Self::AskLinkStage(_)
                | Self::NativeLsfg(lsfg_native::Request::Stage)
                | Self::Watt(watt::Request::Install, _)
                | Self::DeckyStore(_)
                | Self::Launcher(launchers::Request {
                    op: launchers::Operation::Install | launchers::Operation::Export,
                    ..
                })
        )
    }

    pub fn plan(&self, en: bool) -> String {
        self.plan_with_labels(en, |_| None)
    }

    /// Keep the immutable target IDs in the preview even when the UI supplies labels.
    pub fn plan_with_labels(&self, en: bool, label: impl Fn(&str) -> Option<String>) -> String {
        let display = |id: &str| match label(id) {
            Some(name) if !name.is_empty() && name != id && !name.chars().any(char::is_control) => {
                format!("{name}  ({id})")
            }
            _ => id.to_owned(),
        };
        let list = |ids: &[String]| {
            ids.iter()
                .enumerate()
                .map(|(i, id)| format!("{}. {}", i + 1, display(id)))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let scope = match self {
            Self::Flathub(s)
            | Self::Mirror(s, _)
            | Self::Install(s, _)
            | Self::CatalogInstall(s, _)
            | Self::OnlineInstall(s, _)
            | Self::Shortcut(s, _)
            | Self::Uninstall(s, _)
            | Self::Update(s) => Some(match (s, en) {
                (Scope::User, false) => "当前用户",
                (Scope::User, true) => "current user",
                (Scope::System, false) => "系统范围；可能需要系统授权",
                (Scope::System, true) => "system-wide; system authorization may be required",
            }),
            _ => None,
        };
        let detail = match (self, en) {
            (Self::FlatpakLaunch(scope, id), _) => {
                let id=display(id);
                let location = match (scope, en) {
                    (Scope::User, true) => "current user",
                    (Scope::System, true) => "system-wide",
                    (Scope::User, false) => "当前用户",
                    (Scope::System, false) => "系统范围",
                };
                if en {
                    format!("Launch the installed app as the current user.\n\nApp: {id}\nInstallation: {location}")
                } else {
                    format!("以当前用户身份启动已安装的应用。\n\n应用：{id}\n安装位置：{location}")
                }
            }
            (Self::Gaming(request), _) => request.describe(en),
            (Self::VendorGuide(guide), _) => guide.describe(en),
            (Self::Mirror(_, m), true) => format!(
                "Switch only the existing Flathub URL to {} ({}) and refresh metadata. Keep existing GPG verification and restore the old URL after a failed refresh when it is safe to do so.",
                m.label, m.url
            ),
            (Self::Mirror(_, m), false) => format!(
                "仅将已配置的 Flathub 地址切换为 {}（{}）并刷新索引，保留签名校验；刷新失败时在可确认未被并发修改的情况下恢复原地址。",
                m.label, m.url
            ),
            (Self::Clover(request), _) => request.describe(en),
            (Self::Decky(request), _) => request.describe(en),
            (Self::DeckyData(request), _) => request.describe(en),
            (Self::DeckyService(op), _) => op.describe(en),
            (Self::LegacyDeckyUser(op),_)=>op.describe(en).into(),
            (Self::Launcher(op), _) => op.describe(en),
            (Self::DeckyStore(request), _) => request.describe(en),
            (Self::Recovery(op),_)=>op.describe(en),
            (Self::NtfsImage(op), _) => op.describe(en),
            (Self::NtfsPersistent(op), _) => op.describe(en),
            (Self::NtfsSession(op), _) => op.describe(en),
            (Self::NtfsDraft(selection), true) => format!(
                "Validate the unmounted NTFS UUID and export a private backup and candidate of fstab under your home. Do not mount or modify the system.\n\n{}",
                selection.preview_line()
            ),
            (Self::NtfsDraft(selection), false) => format!(
                "核对未挂载的 NTFS UUID，只把 fstab 的私有备份和候选副本导出到用户目录。不挂载、不修改系统。\n\n{}",
                selection.preview_line()
            ),
            (Self::NtfsRollback(draft), true) => format!(
                "Verify both private copies and reconstruct a rollback file in {}. Never writes to /etc/fstab.",
                draft.id()
            ),
            (Self::NtfsRollback(draft), false) => format!(
                "校验 {} 内的两个私有副本，并生成回滚副本。不修改 /etc/fstab。",
                draft.id()
            ),
            (Self::Calibration(op), _) => op.describe(en),
            (Self::Watt(op, Some(path)), _) => {
                let label = if en {
                    "Official archive selected:"
                } else {
                    "已选择官方归档："
                };
                format!("{} {label} {}", op.describe(en), path.display())
            }
            (Self::RemoteDesktop(op), _) => op.describe(en),
            (Self::LegacyAnyDesk(op), _) => op.describe(en).into(),
            (Self::AskLink(op), _) => op.plan(en).into(),
            (Self::AskLinkSetup(path), _) => asklink::setup_plan(path.as_deref(), en),
            (Self::AskLinkStage(None), _) => asklink::plan(en).into(),
            (Self::AskLinkStage(Some(path)), _) if en => format!("Verify the pinned local AskLink package {} and stage to a new private user directory, without downloading or running it.", path.display()),
            (Self::AskLinkStage(Some(path)), _) => format!("核对固定版本的本地 AskLink 包 {}，只暂存到当前用户新的私有目录，不下载或启动。", path.display()),
            (Self::Watt(op, None), _) => op.describe(en).into(),
            (Self::NativeLsfg(op), _) => op.describe(en),
            (Self::Lsfg(op), _) => op.describe(en),
            (Self::HostsDraft, _) => hosts::describe(en),
            (Self::ZramRuntime(op), _) => op.describe(en),
            (Self::ZramDraft(profile), _) => {
                let dest = zram::destination(*profile)
                    .ok()
                    .map(|p| p.display().to_string())
                    .unwrap_or("$HOME/.steamos-toolbox-drafts/".into());
                if en {
                    format!(
                        "Write a new draft to {dest}; refuse to overwrite. No system configuration or active swap is changed.\n\n{}",
                        profile.text()
                    )
                } else {
                    format!(
                        "只把草稿导出到 {dest}，拒绝覆盖已有文件。不修改系统配置或活动 Swap。\n\n{}",
                        profile.text()
                    )
                }
            }
            (Self::SteamCache(request), _) => request.describe(en),
            (Self::ClientRecovery(request), _) => request.describe(en),
            (Self::Flathub(_), true) => "Add the official Flathub remote if missing.".to_owned(),
            (Self::Flathub(_), false) => "仅在缺失时添加官方 Flathub 软件源。".to_owned(),
            (Self::OnlineInstall(_, id), true) => format!(
                "Recheck then install only this exact stable app from Flathub: {id}. No substitute will be installed."
            ),
            (Self::OnlineInstall(_, id), false) => {
                format!("重新核对并安装 Flathub 上这个确切的稳定版：{id}。不会替换成其他软件。")
            }
            (Self::CloverSettingsShortcut, true) => "Create a Desktop shortcut to this Toolbox executable's standalone Clover settings. Keep the Toolbox binary at its current path. No EFI or existing files will be modified.".into(),
            (Self::CloverSettingsShortcut, false) => "在桌面添加此工具箱的独立 Clover 设置快捷方式。请保留工具箱程序的当前位置。不会改动 EFI 或现有文件。".into(),
            (Self::ToolboxShortcut, true) => "Add the running SteamOS Toolbox to your XDG Desktop. Keep the executable at its current path; existing entries are not overwritten.".into(),
            (Self::ToolboxShortcut, false) => "添加运行中的 SteamOS 工具箱到你的 XDG 桌面。请保留当前程序路径，不会覆盖现有入口。".into(),
            (Self::Shortcut(_, id), true) => format!(
                "Create a shortcut for {id} on the current user's Desktop. The app must already be installed in the selected scope. Existing files are not overwritten."
            ),
            (Self::Shortcut(_, id), false) => format!(
                "在当前用户桌面为 {id} 创建快捷方式。应用必须已安装在所选范围，不覆盖已有文件。"
            ),
            (Self::CatalogInstall(_, ids), _) => {
                let mut plan = if en {
                    "Install stable releases from Flathub. Skip installed apps. An alias is used only if the preferred ID is unavailable.".to_owned()
                } else {
                    "从 Flathub 安装稳定版，跳过已安装的应用。仅在首选 ID 不可用时使用同一应用的其他 ID。".to_owned()
                };
                if ids.iter().any(|id| crate::catalog::has_addon(id)) {
                    plan.push_str(if en { " For Fcitx 5, install only missing components (app and Chinese add-on). Default input settings stay unchanged." } else { " Fcitx 5 只补齐缺少的主程序或中文附加包，不更改默认输入法。" });
                }
                format!("{plan}\n\n{}",list(ids))
            }
            (Self::Install(_, ids), true) => format!(
                "Install {} from the configured Flathub remote; required runtimes may also be installed.",
                ids.join(", ")
            ),
            (Self::Install(_, ids), false) => {
                format!(
                    "从已配置的 Flathub 安装 {}，可能同时安装所需运行库。",
                    ids.join("、")
                )
            }
            (Self::Uninstall(_, ids), true) => {
                format!("Uninstall the following apps and preserve their data.\n\n{}", list(ids))
            }
            (Self::Uninstall(_, ids), false) => format!("卸载以下应用，保留应用数据。\n\n{}", list(ids)),
            (Self::Update(_), true) => {
                "Update all Flatpak apps and runtimes in this scope.".to_owned()
            }
            (Self::Update(_), false) => "更新此范围内所有 Flatpak 应用及运行库。".to_owned(),
            (Self::ProtonExternal(target, request), _) => request.describe(*target, en),
            (Self::ProtonOffline(target, request), true) => format!(
                "Install {} into {}. Quit Steam first. After confirmation, verify the archive size and pinned publisher SHA-256. No network access and no overwrite. Restart Steam after installation.\n\nLocal archive\n{}",
                request.tag(),
                target.label(en),
                request.source_path().display()
            ),
            (Self::ProtonOffline(target, request), false) => format!(
                "将 {} 从本地安装到 {}。请先退出 Steam。确认后核对文件大小和固定的发行包 SHA-256，不联网、不覆盖。完成后重启 Steam。\n\n本地安装包\n{}",
                request.tag(),
                target.label(en),
                request.source_path().display()
            ),
            (Self::ProtonXzInstall(target, family, tag), true) => format!(
                "Verify the publisher's stable x86_64 {} ({tag}) SHA-256 and install only for {}. Never touch the other Steam directory. Restart the selected Steam client.",
                family.label(),
                target.label(en)
            ),
            (Self::ProtonXzInstall(target, family, tag), false) => format!(
                "核对发行方 x86_64 稳定版 {}（{tag}）的 SHA-256，仅安装到 {}，不写另一套 Steam 目录。完成后重启所选客户端。",
                family.label(),
                target.label(en)
            ),
            (Self::ProtonInstall(target, tag), true) => format!(
                "Verify official GE-Proton ({tag}) SHA-512 and install only for {} without overwriting existing versions. Restart the selected Steam client.",
                target.label(en)
            ),
            (Self::ProtonInstall(target, tag), false) => format!(
                "校验官方 GE-Proton（{tag}）的 SHA-512，仅安装到 {}，不覆盖已有版本。完成后重启所选客户端。",
                target.label(en)
            ),
            (Self::ProtonRemove(target, tag), true) => format!(
                "Remove Toolbox-managed {tag} only from {}. Quit Steam and confirm no games use this version.",
                target.label(en)
            ),
            (Self::ProtonRemove(target, tag), false) => format!(
                "只从 {} 卸载工具箱安装的 {tag}。请退出 Steam，并确认没有游戏在使用此版本。",
                target.label(en)
            ),
        };
        match scope {
            Some(s) => format!("[{s}] {detail}"),
            None => detail,
        }
    }

    pub fn execute(&self, cancel: &AtomicBool) -> Result<Option<String>, String> {
        if !self.allowed_on(crate::system::BuildArchitecture::current()) {
            return Err(
                "This action is not available on this build architecture; no changes made.".into(),
            );
        }
        match self {
            Self::Flathub(scope) => flatpak::add_flathub(*scope),
            Self::Mirror(scope, m) => flatpak::set_mirror(*scope, *m),
            Self::Install(scope, id) => flatpak::install_cancellable(*scope, id, cancel),
            Self::OnlineInstall(scope, id) => {
                flatpak::online_install_cancellable(*scope, id, cancel)
            }
            Self::FlatpakLaunch(scope, id) => flatpak::launch(*scope, id),
            Self::Shortcut(scope, id) => {
                return shortcuts::create(*scope, id)
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::CloverSettingsShortcut | Self::ToolboxShortcut => {
                return shortcuts::create_toolbox_shortcut(matches!(
                    self,
                    Self::CloverSettingsShortcut
                ))
                .map(|p| Some(p.display().to_string()))
                .map_err(|e| e.to_string());
            }
            Self::CatalogInstall(scope, ids) => {
                return flatpak::catalog_install_cancellable(*scope, ids, cancel).map(Some);
            }
            Self::Uninstall(scope, id) => flatpak::uninstall_cancellable(*scope, id, cancel),
            Self::Update(scope) => flatpak::update_cancellable(*scope, cancel),
            Self::ProtonExternal(target, request) => {
                return request
                    .run(*target)
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::ProtonOffline(target, request) => {
                return request
                    .install(*target, cancel)
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            Self::ProtonXzInstall(target, family, tag) => {
                return proton::install_xz(*target, *family, tag, cancel)
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            Self::ProtonInstall(target, tag) => {
                return proton::install(*target, tag, cancel)
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            Self::ProtonRemove(target, tag) => {
                proton::remove(*target, tag).map_err(|e| e.to_string())
            }
            Self::Gaming(request) => return request.execute(),
            Self::VendorGuide(guide) => return guide.open(),
            Self::Launcher(op) => {
                return op
                    .execute(cancel)
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::LegacyDeckyUser(op) => {
                return op
                    .apply()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::DeckyService(op) => {
                return op
                    .execute()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::DeckyStore(request) => {
                return request
                    .execute(cancel)
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::DeckyData(request) => {
                return request
                    .execute()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::Decky(request) => {
                return request
                    .execute()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::Clover(request) => {
                return request
                    .execute()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::Recovery(op) => return op.export().map(Some).map_err(|e| e.to_string()),
            Self::NtfsImage(request) => {
                return request
                    .execute()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::NtfsPersistent(request) => {
                return request.execute().map(Some).map_err(|e| e.to_string());
            }
            Self::NtfsSession(request) => {
                return request.execute().map(Some).map_err(|e| e.to_string());
            }
            Self::NtfsDraft(selection) => {
                return selection
                    .export()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::NtfsRollback(draft) => {
                return draft
                    .export()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::Calibration(op) => return op.launch().map(Some).map_err(|e| e.to_string()),
            Self::RemoteDesktop(op) => return op.execute(cancel).map(Some),
            Self::AskLink(op) => return op.execute().map(Some).map_err(|e| e.to_string()),
            Self::AskLinkSetup(path) => {
                return asklink::setup(path.as_deref(), cancel)
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            Self::AskLinkStage(path) => {
                return asklink::stage_cancellable(path.as_deref(), cancel)
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            Self::LegacyAnyDesk(op) => return op.execute().map(Some).map_err(|e| e.to_string()),
            Self::Watt(op, local) => {
                return op
                    .execute(local.as_deref(), cancel)
                    .map(Some)
                    .map_err(|e| e.to_string());
            }
            Self::NativeLsfg(op) => return op.execute(cancel).map(Some).map_err(|e| e.to_string()),
            Self::Lsfg(op) => return op.execute().map(Some).map_err(|e| e.to_string()),
            Self::HostsDraft => return hosts::export().map(Some).map_err(|e| e.to_string()),
            Self::ZramRuntime(request) => {
                return request.execute().map(Some).map_err(|e| e.to_string());
            }
            Self::ZramDraft(profile) => {
                return zram::export(*profile)
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
            Self::ClientRecovery(request) => {
                return request.execute().map(Some).map_err(|e| e.to_string());
            }
            Self::SteamCache(request) => {
                return request
                    .execute()
                    .map(|p| Some(p.display().to_string()))
                    .map_err(|e| e.to_string());
            }
        }
        .map(|_| None)
    }
}

#[cfg(test)]
mod architecture_tests {
    use super::*;
    use crate::system::BuildArchitecture;

    #[test]
    fn cancelled_software_actions_never_start_flatpak() {
        for op in [
            "install",
            "online-install",
            "catalog-install",
            "uninstall",
            "update",
        ] {
            let id = if op == "update" {
                ""
            } else {
                "org.mozilla.firefox"
            };
            let action = Action::parse(op, Scope::User, id).unwrap();
            assert!(action.can_cancel());
            assert!(
                action
                    .execute(&AtomicBool::new(true))
                    .unwrap_err()
                    .to_lowercase()
                    .contains("cancel"),
                "{op}"
            );
        }
    }

    #[test]
    fn installation_plan_only_mentions_selected_addons() {
        for english in [true, false] {
            for (id, addon) in [("com.tencent.WeChat", false), ("org.fcitx.Fcitx5", true)] {
                let plan = Action::parse("catalog-install", Scope::User, id)
                    .unwrap()
                    .plan(english);
                assert_eq!(plan.contains("Fcitx 5"), addon);
                assert!(plan.contains(id));
            }
        }
    }

    #[test]
    fn architecture_policy_allows_portable_actions_but_blocks_platform_specific_actions() {
        for (op, arg, expected) in [
            ("install", "org.mozilla.firefox", true),
            ("flatpak-launch", "org.mozilla.firefox", true),
            ("toolbox-desktop-shortcut", "", true),
            ("vendor-guide", "anydesk", true),
            ("ge-install", "latest", false),
            ("decky-service-install", "", false),
            ("decky-user-park", "", false),
            ("decky-user-restore", "", false),
            ("clover-esp-backup", "/esp", false),
            ("lsfg-native-install", "", false),
            ("krdc-install", "", false),
            ("anydesk-install", "", false),
            ("anydesk-update", "", false),
            ("anydesk-launch", "", false),
            ("anydesk-remove", "", false),
            ("krdc-update", "", false),
            ("asklink-install", "", false),
            ("asklink-setup", "", false),
            ("asklink-uninstall", "", false),
            ("asklink-reinstall", "", false),
            ("watt-desktop-shortcut", "", false),
            ("watt-desktop-remove", "", false),
            ("asklink-launch", "", false),
            ("asklink-remove", "", false),
            ("asklink-purge", "", false),
            ("asklink-stage", "", false),
            ("asklink-verify", "", false),
            ("asklink-park", "", false),
            ("asklink-restore", "", false),
            (
                "clover-upstream-migrate-display",
                "/tmp/CloverV2-5176.zip|clover-Testing",
                false,
            ),
        ] {
            let op = Action::parse(op, Scope::User, arg).unwrap();
            assert!(op.allowed_on(BuildArchitecture::X86_64));
            assert_eq!(op.allowed_on(BuildArchitecture::Aarch64), expected);
            assert_eq!(op.allowed_on(BuildArchitecture::Other), expected);
        }
    }
}
