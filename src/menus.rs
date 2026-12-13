//! A command and both of its labels travel together when a menu changes.
use super::{CommandChoice, Toolbox};
use slint::{Model, ModelRc, VecModel};

mod proton;

type Entry = (&'static str, &'static str, &'static str, &'static str);

fn choices(entries: &[Entry]) -> ModelRc<CommandChoice> {
    ModelRc::new(VecModel::from(
        entries
            .iter()
            .map(|&(op, target, zh, en)| CommandChoice {
                op: op.into(),
                target: target.into(),
                zh: zh.into(),
                en: en.into(),
            })
            .collect::<Vec<_>>(),
    ))
}

pub(super) fn create() -> Result<Toolbox, slint::PlatformError> {
    let app = Toolbox::new()?;
    super::desktop::bind(&app);
    proton::bind(&app);
    app.on_catalog_count(|ids| ids.split(',').filter(|s| !s.trim().is_empty()).count() as i32);
    app.on_catalog_contains(|selection, id| selection.split(',').any(|s| s.trim() == id.as_str()));
    app.on_catalog_toggle(|selection, id, selected| {
        let mut ids: Vec<_> = selection
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        ids.retain(|existing| *existing != id.as_str());
        if selected && ids.len() < 40 {
            ids.push(id.as_str());
        }
        ids.join(", ").into()
    });

    app.on_filter_decky(super::report::filter_decky);
    app.on_menu_labels(|items, english| {
        ModelRc::new(VecModel::from(
            items
                .iter()
                .map(|row| if english { row.en } else { row.zh })
                .collect::<Vec<_>>(),
        ))
    });
    app.set_watt_choices(choices(WATT));
    app.set_remote_choices(choices(REMOTE));
    app.set_graphics_choices(choices(GRAPHICS));
    app.set_service_choices(choices(SERVICE));
    app.set_plugins_choices(choices(PLUGINS));
    app.set_ntfs_choices(choices(NTFS));
    app.set_repair_choices(choices(NTFS_REPAIR));
    app.set_esp_choices(choices(ESP));
    app.set_vendor_choices(choices(VENDOR));
    Ok(app)
}

const MANAGEMENT: &[Entry] = &[
    ("flathub", "", "添加 Flathub", "Add Flathub"),
    (
        "catalog-install",
        "",
        "从软件库安装",
        "Install from catalog",
    ),
    ("uninstall", "", "卸载应用", "Uninstall app"),
    ("update", "", "更新 Flatpak", "Update Flatpaks"),
    (
        "ge-install",
        "",
        "安装 Proton 兼容层",
        "Install Proton tools",
    ),
    ("ge-remove", "", "卸载 Proton 兼容层", "Remove Proton tool"),
    ("shader-backup", "", "备份着色器", "Back up shaders"),
    ("shader-restore", "", "恢复着色器", "Restore shaders"),
    (
        "shader-purge",
        "",
        "永久删除着色器备份",
        "Delete shader backup",
    ),
    (
        "compat-backup",
        "",
        "备份 Proton 前缀",
        "Back up Proton prefix",
    ),
    (
        "compat-restore",
        "",
        "恢复 Proton 前缀",
        "Restore Proton prefix",
    ),
    (
        "compat-purge",
        "",
        "永久删除 Proton 备份及存档",
        "Delete Proton backup and its saves",
    ),
];

const WATT: &[Entry] = &[
    (
        "watt-install",
        "",
        "安装 Watt Toolkit",
        "Install Watt Toolkit",
    ),
    ("watt-launch", "", "打开 Watt Toolkit", "Open Watt Toolkit"),
    ("watt-remove", "", "移出 Watt Toolkit", "Park Watt Toolkit"),
    (
        "watt-restore",
        "",
        "恢复 Watt Toolkit",
        "Restore Watt Toolkit",
    ),
];

const REMOTE: &[Entry] = &[
    (
        "krdc-install",
        "",
        "安装 KRDC 客户端",
        "Install KRDC client",
    ),
    ("krdc-launch", "", "打开 KRDC 客户端", "Open KRDC client"),
    ("krdc-remove", "", "卸载 KRDC 客户端", "Remove KRDC client"),
    (
        "vendor-guide",
        "anydesk",
        "AnyDesk 官方支持",
        "AnyDesk official support",
    ),
    (
        "vendor-guide",
        "todesk",
        "ToDesk 官方 Linux 指南",
        "ToDesk official Linux guide",
    ),
    (
        "vendor-guide",
        "asklink",
        "AskLink 官方下载页",
        "AskLink official download page",
    ),
    (
        "vendor-guide",
        "uu",
        "网易 UU 主机加速官网",
        "NetEase UU official overview",
    ),
    (
        "vendor-guide",
        "xunyou",
        "迅游官方下载页",
        "Xunyou official download page",
    ),
    (
        "vendor-guide",
        "qiyou",
        "奇游联机宝官方说明",
        "Qiyou official console guide",
    ),
    (
        "vendor-guide",
        "tomoon",
        "ToMoon 上游项目",
        "ToMoon upstream project",
    ),
    (
        "anydesk-legacy-park",
        "",
        "移出旧版 AnyDesk 便携版",
        "Park old AnyDesk portable",
    ),
    (
        "anydesk-legacy-restore",
        "",
        "恢复旧版 AnyDesk 便携版",
        "Restore old AnyDesk portable",
    ),
    (
        "asklink-stage",
        "",
        "暂存 AskLink 程序文件",
        "Stage AskLink package",
    ),
    (
        "asklink-verify",
        "",
        "校验 AskLink 文件",
        "Verify AskLink files",
    ),
    (
        "asklink-park",
        "",
        "移出 AskLink 文件",
        "Park AskLink files",
    ),
    (
        "asklink-restore",
        "",
        "恢复 AskLink 文件",
        "Restore AskLink files",
    ),
    (
        "anydesk-install",
        "",
        "安装 AnyDesk Flatpak",
        "Install AnyDesk Flatpak",
    ),
    (
        "anydesk-update",
        "",
        "更新 AnyDesk Flatpak",
        "Update AnyDesk Flatpak",
    ),
    (
        "anydesk-launch",
        "",
        "打开 AnyDesk Flatpak",
        "Open AnyDesk Flatpak",
    ),
    (
        "anydesk-remove",
        "",
        "卸载 AnyDesk Flatpak",
        "Remove AnyDesk Flatpak",
    ),
    ("krdc-update", "", "更新 KRDC", "Update KRDC"),
    (
        "asklink-install",
        "",
        "安装已暂存的 AskLink",
        "Install staged AskLink",
    ),
    ("asklink-launch", "", "打开 AskLink", "Open AskLink"),
    (
        "asklink-remove",
        "",
        "卸载 AskLink 菜单入口",
        "Remove AskLink menu entry",
    ),
    (
        "asklink-purge",
        "",
        "永久删除 AskLink 程序文件",
        "Delete AskLink files permanently",
    ),
];

const GRAPHICS: &[Entry] = &[
    (
        "lsfg-flatpak-install",
        "auto",
        "为 Flatpak Steam 安装 LSFG-VK",
        "Install LSFG-VK for Flatpak Steam",
    ),
    (
        "lsfg-flatpak-remove",
        "24.08",
        "卸载工具箱安装的 LSFG-VK 24.08",
        "Remove own LSFG-VK 24.08",
    ),
    (
        "lsfg-flatpak-remove",
        "25.08",
        "卸载工具箱安装的 LSFG-VK 25.08",
        "Remove own LSFG-VK 25.08",
    ),
    (
        "lsfg-native-install",
        "",
        "暂存原生 LSFG-VK",
        "Stage native LSFG-VK",
    ),
    (
        "lsfg-native-remove",
        "",
        "移出原生 LSFG-VK",
        "Park native LSFG-VK",
    ),
    (
        "lsfg-native-restore",
        "",
        "恢复原生 LSFG-VK",
        "Restore native LSFG-VK",
    ),
];

const SERVICE: &[Entry] = &[
    (
        "decky-service-install",
        "",
        "安装 Decky 用户服务",
        "Install Decky user service",
    ),
    (
        "decky-service-remove",
        "",
        "卸载用户服务",
        "Uninstall user service",
    ),
    (
        "decky-service-start",
        "",
        "启动用户服务",
        "Start user service",
    ),
    (
        "decky-service-stop",
        "",
        "停止用户服务",
        "Stop user service",
    ),
    (
        "decky-service-update",
        "",
        "更新已停止的 Decky",
        "Update stopped Decky Loader",
    ),
    (
        "decky-service-rollback-update",
        "",
        "回退已停止的 Decky",
        "Roll back stopped Decky Loader",
    ),
    (
        "decky-user-park",
        "",
        "移出旧版已禁用的用户服务",
        "Park old disabled user unit",
    ),
    (
        "decky-user-restore",
        "",
        "恢复旧版已禁用的用户服务",
        "Restore old disabled user unit",
    ),
    (
        "decky-service-install-stopped",
        "",
        "安装但不启动",
        "Install without starting",
    ),
    (
        "decky-service-activate",
        "",
        "迁移后启用并启动",
        "Enable and start after migration",
    ),
];

const PLUGINS: &[Entry] = &[
    (
        "decky-plugin-install",
        "",
        "安装 Decky 插件 ZIP",
        "Install plugin ZIP",
    ),
    ("decky-plugin-update", "", "从 ZIP 更新", "Update from ZIP"),
    ("decky-plugin-remove", "", "移出插件", "Remove plugin"),
    ("decky-plugin-restore", "", "恢复插件", "Restore plugin"),
    (
        "decky-vendor-install",
        "",
        "安装 LSFG-VK / Framegen",
        "Install LSFG-VK / Framegen",
    ),
    (
        "decky-vendor-update",
        "",
        "更新 LSFG-VK / Framegen",
        "Update LSFG-VK / Framegen",
    ),
];

const NTFS: &[Entry] = &[
    (
        "ntfs-register-ro",
        "",
        "登记只读自动挂载",
        "Register read-only automount",
    ),
    ("ntfs-mount-ro", "", "临时只读挂载", "Mount read-only"),
    (
        "ntfs-unmount",
        "",
        "卸载本工具挂载",
        "Unmount Toolbox mount",
    ),
    (
        "ntfs-unregister",
        "",
        "撤销工具箱自动挂载",
        "Remove Toolbox automount",
    ),
    ("ntfs-draft", "", "持久挂载草稿", "Persistent mount draft"),
    ("ntfs-rollback", "", "恢复副本", "Rollback copy"),
];

const NTFS_REPAIR: &[Entry] = &[
    (
        "ntfs-windows-recovery",
        "",
        "导出 Windows 数据盘修复脚本",
        "Export Windows data volume repair script",
    ),
    (
        "ntfs-flags",
        "",
        "检查 NTFS 脏标志",
        "Check NTFS dirty flag",
    ),
    (
        "ntfs-check",
        "",
        "只读一致性检查",
        "Check consistency (read-only)",
    ),
    (
        "ntfs-hibernation",
        "",
        "检查休眠标记",
        "Check hibernation marker",
    ),
    (
        "ntfs-boot-capture",
        "",
        "备份引导扇区",
        "Back up boot sectors",
    ),
];

pub(super) fn is_ntfs_repair(op: &str) -> bool {
    NTFS_REPAIR.iter().any(|entry| entry.0 == op)
}

const ESP: &[Entry] = &[
    ("clover-backup", "", "备份 Clover", "Back up Clover"),
    (
        "clover-rehearse",
        "",
        "演练恢复 Clover",
        "Rehearse Clover restore",
    ),
    ("clover-esp-backup", "", "完整 EFI 备份", "Whole EFI backup"),
    ("clover-esp-rehearse", "", "文件恢复演练", "Rehearse files"),
    (
        "clover-esp-verify",
        "",
        "校验 EFI 文件",
        "Verify mounted EFI",
    ),
    (
        "clover-release-stage",
        "",
        "保存 Clover 引导文件",
        "Stage official Clover ZIP",
    ),
    (
        "clover-release-verify",
        "",
        "校验 Clover 文件",
        "Verify staged Clover",
    ),
    (
        "clover-release-rehearse",
        "",
        "生成 Clover 演练文件",
        "Prepare isolated Clover VM",
    ),
    (
        "clover-upstream-candidate",
        "",
        "准备官方整套文件",
        "Prepare full official tree",
    ),
    (
        "clover-upstream-migrate",
        "",
        "迁移菜单偏好",
        "Carry over menu settings",
    ),
    (
        "clover-upstream-migrate-display",
        "",
        "迁移菜单和分辨率",
        "Menu and resolution",
    ),
];

const VENDOR: &[Entry] = &[
    (
        "clover-vendor-install-new",
        "",
        "首次整套安装",
        "First full install",
    ),
    (
        "clover-vendor-install-park",
        "",
        "撤回首次安装",
        "Park initial install",
    ),
];

pub(super) fn title(op: &str, english: bool) -> String {
    let pair = match op.strip_suffix("-flatpak").unwrap_or(op) {
        "install" => ("安装应用", "Install apps"),
        "flathub-mirror" => ("更换 Flathub 镜像", "Change Flathub mirror"),
        "toolbox-desktop-shortcut" => ("创建工具箱快捷方式", "Create Toolbox shortcut"),
        "decky-store-install" => ("安装 Decky 插件", "Install Decky plugin"),
        "decky-store-update" => ("更新 Decky 插件", "Update Decky plugin"),
        "game-install" => ("安装游戏客户端", "Install game client"),
        "game-launch" => ("启动游戏客户端", "Open game client"),
        "game-guide" => ("打开游戏指南", "Open game guide"),
        "deck-calibrate-sticks" => ("校准摇杆", "Calibrate thumbsticks"),
        "deck-calibrate-triggers" => ("校准扳机", "Calibrate triggers"),
        "hosts-steam-draft" => ("导出 Hosts 草稿", "Export Hosts draft"),
        "proton-offline" => ("离线安装 Proton", "Install Proton offline"),
        "ge-install" => ("安装 GE-Proton", "Install GE-Proton"),
        "ge-remove" => ("卸载 GE-Proton", "Remove GE-Proton"),
        "cachy-install" => ("安装 CachyOS SLR", "Install CachyOS SLR"),
        "cachy-remove" => ("卸载 CachyOS SLR", "Remove CachyOS SLR"),
        "dw-install" => ("安装 DW Proton", "Install DW Proton"),
        "dw-remove" => ("卸载 DW Proton", "Remove DW Proton"),
        "proton-external-park" => ("移出外部 Proton", "Park external Proton"),
        "zram-pause" => ("暂停 ZRAM", "Pause ZRAM"),
        "zram-resume" => ("恢复 ZRAM", "Resume ZRAM"),
        "zram-export" => ("导出 ZRAM 草稿", "Export ZRAM draft"),
        "clover-backup" => ("备份 Clover", "Back up Clover"),
        "clover-settings-draft" => ("生成 Clover 草稿", "Create Clover draft"),
        "vendor-guide" => ("打开厂商指南", "Open publisher guide"),
        "online-install" => ("在线安装应用", "Install online app"),
        "flatpak-launch" => ("启动应用", "Launch app"),
        "flatpak-shortcut" => ("创建应用快捷方式", "Create app shortcut"),
        "proton-external-restore" | "proton-external-restore-flatpak" => {
            ("恢复外部 Proton", "Restore external Proton")
        }
        "clover-settings-apply" => ("应用 Clover 设置", "Apply Clover settings"),
        "clover-settings-rollback" => ("撤销 Clover 设置", "Roll back Clover settings"),
        _ => [
            MANAGEMENT,
            WATT,
            REMOTE,
            GRAPHICS,
            SERVICE,
            PLUGINS,
            NTFS,
            NTFS_REPAIR,
            ESP,
            VENDOR,
        ]
        .into_iter()
        .flatten()
        .find(|entry| entry.0 == op)
        .map(|e| (e.2, e.3))
        .unwrap_or((op, op)),
    };
    let text = if english { pair.1 } else { pair.0 };
    if op.ends_with("-flatpak") {
        format!("{text} · Flatpak Steam")
    } else {
        text.to_owned()
    }
}
