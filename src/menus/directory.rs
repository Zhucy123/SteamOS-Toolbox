//! The original toolbox's *navigation* tree, not an action dispatcher.
//! Entries only select a form and its initial choice. In particular, neither
//! a search result nor a task link contains a command, path or device target.
use super::{REMOTE, Toolbox};
use crate::{Directory, FeatureRow};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

type Label = (&'static str, &'static str);

struct Item {
    key: &'static str,
    label: Label,
    note: Label,
    link: Link,
}

#[derive(Clone, Copy)]
enum Link {
    Group(&'static [Item]),
    Unavailable,
    // Existing desktop page, tab, and initial choice. These page IDs must
    // remain stable for history, authorization, and inventory validation.
    Form(i32, i32, i32),
    Product(&'static str, i32),
    Loader(i32),
    Plugin(&'static str, i32),
}

use Link::*;

const fn item(key: &'static str, label: Label, note: Label, link: Link) -> Item {
    Item {
        key,
        label,
        note,
        link,
    }
}

const GUIDE: Label = (
    "仅打开厂商指南，不安装",
    "Publisher guide only · no install",
);
const ZIP: Label = (
    "通用 ZIP，未核验专用包",
    "Generic ZIP only · package unverified",
);
const PARK: Label = (
    "通用移出，需自行选择插件目录",
    "Generic removal · choose the plugin folder",
);
const PINNED: Label = ("核验固定版本的本地 ZIP", "Verified version · local ZIP");
const UNAVAILABLE: Label = ("暂不可用", "Unavailable");

// Mirrors category_meta / build_category_tree in steamdeck_toolbox 2.2.3.
// Keep new tools after the original leaves within the closest category.
#[rustfmt::skip]
const CATEGORIES: &[(i32, Label, &[Item])] = &[
    (14, ("系统优化", "System Optimization"), &[
        item("install_chinese_source", ("切换软件源", "Switch software source"), ("Flathub · 国内 / 官方", "Flathub · China / Official"), Form(12, 2, 0)),
        item("adjust_swap", ("调整虚拟内存", "Adjust virtual memory"), ("Swap · ZRAM · Cryo", "Swap · ZRAM · Cryo"), Form(4, 0, 0)),
        item("fix_disk_write_error", ("修复磁盘写入错误", "Disk write errors"), ("NTFS · 原盘只读，修复副本", "NTFS · original read-only, repair copies"), Form(4, 3, 0)),
        item("clear_hosts_cache", ("清理 Steam hosts", "Clean Steam hosts"), ("系统授权 / 恢复 / 导出草稿", "Authorization / restore / draft"), Form(8, 1, 0)),
        item("grp_calibrate", ("校准设备", "Calibrate device"), ("摇杆 / 扳机", "Thumbsticks / triggers"), Group(&[
            item("calibrate_joystick_stick", ("校准摇杆", "Calibrate thumbsticks"), ("打开 Deck 校准工具", "Open the Deck utility"), Form(8, 2, 0)),
            item("calibrate_joystick_trigger", ("校准扳机", "Calibrate triggers"), ("打开 Deck 校准工具", "Open the Deck utility"), Form(8, 3, 0)),
        ])),
        item("steamdeck_cache_manager", ("Steam 缓存管理", "Steam cache manager"), ("着色器 / 兼容前缀", "Shaders / prefixes"), Form(9, 0, 0)),
        item("ge_proton_manager", ("兼容层管理", "Compatibility layers"), ("GE-Proton · CachyOS · DW Proton", "GE-Proton · CachyOS · DW Proton"), Form(13, 0, 0)),
        item("grp_emergency", ("急救重置", "Emergency reset"), ("Steam / Gamescope", "Steam / Gamescope"), Group(&[
            item("emergency_steam_reset", ("重置 Steam 配置", "Reset Steam settings"), ("备份并重置 / 恢复", "Back up and reset / restore"), Form(8, 4, 1)),
            item("emergency_gamescope_reset", ("重置 Gamescope / 游戏模式", "Reset Gamescope / Game Mode"), ("备份并重置 / 恢复", "Back up and reset / restore"), Form(8, 4, 2)),
        ])),
        item("grp_boot", ("引导与双系统", "Boot & dual boot"), ("Clover / EFI / 互通盘", "Clover / EFI / shared disk"), Group(&[
            item("clover_install_or_reinstall", ("安装 / 重装 Clover", "Install / reinstall Clover"), ("需核验 EFI 分区", "Verified EFI partition required"), Form(7, 0, 0)),
            item("fix_boot", ("修复引导", "Fix boot order"), ("桌面暂不支持修改启动顺序", "Boot order changes unavailable in the GUI"), Unavailable),
            item("fix_shared_disk", ("修复互通盘", "Shared disk"), ("NTFS · 只读挂载与草稿", "NTFS · read-only mounts and drafts"), Form(4, 1, 0)),
            item("efi", ("EFI 引导", "EFI boot"), ("检查 / 备份 / 镜像副本", "Check / backup / image copies"), Form(4, 2, 0)),
        ])),
        item("storage", ("占用详情", "Storage details"), ("Steam 游戏库", "Steam libraries"), Form(2, 0, 0)),
        item("backups", ("恢复备份", "Restore backups"), ("游戏数据与已移出的工具", "Game data and parked tools"), Form(10, 0, 0)),
        item("system_report", ("系统工具报告", "System tools report"), ("只读", "Read only"), Form(4, 0, 0)),
    ]),
    (15, ("插件相关", "Plugins"), &[
        item("grp_plugin_store", ("Decky 插件商店", "Decky plugin store"), ("安装 / 卸载 / 用户服务", "Install / uninstall / user service"), Group(&[
            item("install_plugin_store", ("安装插件商店", "Install plugin store"), ("Decky 用户服务", "Decky user service"), Loader(0)),
            item("uninstall_plugin_store", ("卸载插件商店", "Uninstall plugin store"), ("仅工具箱用户服务", "Managed user service only"), Loader(1)),
            item("decky_tools", ("Decky 管理", "Manage Decky"), ("官方目录 / 本地 ZIP / 数据备份", "Catalogue / local ZIP / data backup"), Form(5, 3, 0)),
        ])),
        item("grp_tomoon", ("ToMoon 插件", "ToMoon plugin"), ("仅提供指南", "Guide only"), Group(&[
            item("install_tomoon_install", ("ToMoon 指南", "ToMoon guide"), GUIDE, Product("tomoon", 0)),
            item("install_tomoon_uninstall", ("卸载 ToMoon", "Uninstall ToMoon"), ("不支持旧版 root 插件", "Legacy root plugin unsupported"), Unavailable),
        ])),
        item("grp_freedeck", ("Freedeck 插件", "Freedeck plugin"), ("通用插件工具", "Generic tools only"), Group(&[
            item("install_freedeck_install", ("Freedeck · 本地安装 / 更新", "Freedeck · local install / update"), ZIP, Plugin("freedeck", 0)),
            item("install_freedeck_uninstall", ("移出 Freedeck", "Park Freedeck"), PARK, Plugin("freedeck", 2)),
        ])),
        item("grp_lsfg", ("LSFG-VK 插件", "LSFG-VK plugin"), ("安装 / 更新 / 移出", "Install / update / park"), Group(&[
            item("install_decky_lsfg_vk_install", ("安装 / 更新 LSFG-VK", "Install / update LSFG-VK"), PINNED, Plugin("lsfg", 4)),
            item("install_decky_lsfg_vk_uninstall", ("移出 LSFG-VK", "Park LSFG-VK"), PARK, Plugin("lsfg", 2)),
        ])),
        item("grp_framegen", ("Framegen 插件", "Framegen plugin"), ("安装 / 更新 / 移出", "Install / update / park"), Group(&[
            item("install_decky_framegen_install", ("安装 / 更新 Framegen", "Install / update Framegen"), PINNED, Plugin("framegen", 4)),
            item("install_decky_framegen_uninstall", ("移出 Framegen", "Park Framegen"), PARK, Plugin("framegen", 2)),
        ])),
        item("grp_cheatdeck", ("CheatDeck 插件", "CheatDeck plugin"), ("通用插件工具", "Generic tools only"), Group(&[
            item("install_cheatdeck_install", ("CheatDeck · 本地安装 / 更新", "CheatDeck · local install / update"), ZIP, Plugin("cheatdeck", 0)),
            item("install_cheatdeck_uninstall", ("移出 CheatDeck", "Park CheatDeck"), PARK, Plugin("cheatdeck", 2)),
        ])),
        item("graphics", ("LSFG-VK 图形扩展", "LSFG-VK graphics extension"), ("运行库，不是 Decky 插件", "Runtime, not a Decky plugin"), Form(5, 2, 0)),
    ]),
    (16, ("软件安装", "Software Installation"), &[
        item("install_anydesk", ("AnyDesk", "AnyDesk"), ("远程桌面 · Flatpak", "Remote desktop · Flatpak"), Product("anydesk", 0)),
        item("install_todesk", ("ToDesk", "ToDesk"), GUIDE, Product("todesk", 0)),
        item("install_asklink", ("AskLink 远程", "AskLink Remote"), ("当前用户安装与恢复", "Install and restore for this user"), Product("asklink", 0)),
        item("install_flatpak_apps_gui", ("安装 Flatpak 应用", "Install Flatpak apps"), ("软件库 / 在线搜索", "Catalogue / online search"), Form(12, 0, 0)),
        item("install_yellow_duck_software", ("小黄鸭软件", "Lossless Scaling"), ("Lossless Scaling · 交给 Steam 安装", "Hand off installation to Steam"), Form(5, 0, 3)),
        item("grp_third_party", ("第三方游戏平台", "Third-party game platforms"), ("Ubisoft · Epic · Battle.net", "Ubisoft · Epic · Battle.net"), Group(&[
            item("install_third_party_platform", ("安装第三方游戏平台", "Install launcher"), ("官方启动器 · 独立前缀", "Official launcher · dedicated prefix"), Form(5, 1, 0)),
            item("uninstall_third_party_platform", ("卸载第三方游戏平台", "Remove launcher"), ("移出独立前缀，可恢复", "Park the dedicated prefix"), Form(5, 1, 2)),
        ])),
        item("more_software", ("更多工具", "More tools"), ("KRDC / 游戏客户端 / 桌面与旧版迁移", "KRDC / clients / desktop migration"), Group(&[
            item("krdc", ("KRDC 客户端", "KRDC client"), ("远程桌面 · RDP / VNC", "Remote desktop · RDP / VNC"), Product("krdc", 0)),
            item("clients", ("游戏客户端", "Game clients"), ("Heroic · Lutris", "Heroic · Lutris"), Form(5, 0, 0)),
            item("desktop", ("桌面与旧版迁移", "Desktop & migration"), ("快捷方式 / 图标 / 旧版偏好", "Shortcuts / icons / preferences"), Product("desktop", 0)),
        ])),
    ]),
    (17, ("网络工具", "Network Tools"), &[
        item("install_uu_accelerator", ("UU 加速器插件", "UU accelerator plugin"), GUIDE, Product("uu", 0)),
        item("install_xunyou_accelerator", ("迅游加速器插件", "Xunyou accelerator plugin"), GUIDE, Product("xunyou", 0)),
        item("install_qiyou_accelerator", ("奇游联机宝加速插件", "Qiyou accelerator plugin"), GUIDE, Product("qiyou", 0)),
        item("grp_watt", ("Watt Toolkit (Steam++)", "Watt Toolkit (Steam++)"), ("安装 / 移出 / 恢复", "Install / park / restore"), Group(&[
            item("watt_toolkit_install", ("安装 Watt Toolkit", "Install Watt Toolkit"), ("当前用户 · 不添加证书", "Current user · no certificate changes"), Product("watt", 0)),
            item("watt_toolkit_trust_cert", ("信任证书", "Trust certificate"), ("不支持添加系统信任", "Adding system trust is unsupported"), Unavailable),
            item("watt_toolkit_uninstall", ("卸载 Watt Toolkit", "Uninstall Watt Toolkit"), ("移出程序，可恢复", "Park the app for later restore"), Product("watt", 2)),
        ])),
    ]),
    (18, ("更新和卸载软件", "Update & Uninstall"), &[
        item("update_installed_apps", ("更新已安装应用", "Update installed apps"), ("Flatpak · 当前用户 / 系统范围", "Flatpak · current user / system"), Form(12, 1, 1)),
        item("grp_uninstall_apps", ("卸载已安装应用", "Uninstall installed apps"), ("AnyDesk / ToDesk / Flatpak", "AnyDesk / ToDesk / Flatpak"), Group(&[
            item("uninstall_anydesk", ("卸载 AnyDesk", "Uninstall AnyDesk"), ("Flatpak / 移出旧版便携程序", "Flatpak / park old portable app"), Product("anydesk", 1)),
            item("uninstall_todesk", ("卸载 ToDesk", "Uninstall ToDesk"), UNAVAILABLE, Unavailable),
            item("uninstall_other_flatpak_apps", ("卸载其他已安装应用", "Uninstall other apps"), ("已安装的 Flatpak 应用", "Installed Flatpak apps"), Form(12, 1, 0)),
        ])),
    ]),
];

impl Item {
    fn destination(&self) -> (i32, i32, i32, &'static str) {
        match self.link {
            Group(_) | Unavailable => (0, 0, 0, ""),
            Form(page, panel, choice) => (page, panel, choice, ""),
            Product(name, choice) => (12, 3, choice, name),
            Loader(choice) => (5, 3, choice, "loader"),
            Plugin(name, choice) => (5, 3, choice, name),
        }
    }

    fn visible(&self, limited: bool) -> bool {
        if let Group(children) = self.link {
            return children.iter().any(|item| item.visible(limited));
        }
        if self.key == "system_report" {
            return limited;
        }
        !limited || matches!(self.link, Form(2 | 12, _, _) | Product("desktop", _))
    }
}

#[derive(Default, Clone, Copy)]
struct Capabilities {
    limited: bool,
    sticks: bool,
    triggers: bool,
    loader: bool,
}

impl Capabilities {
    fn row(self, item: &Item, section: i32, child: bool) -> FeatureRow {
        let (page, panel, choice, product) = item.destination();
        let note = match item.link {
            Loader(_) if !self.loader => Some((
                "此系统不支持 Decky 用户服务",
                "Decky user service unavailable here",
            )),
            Form(8, 2, _) if !self.sticks => {
                Some(("未检测到摇杆校准工具", "Thumbstick utility unavailable"))
            }
            Form(8, 3, _) if !self.triggers => {
                Some(("未检测到扳机校准工具", "Trigger utility unavailable"))
            }
            _ => None,
        };
        let (zh, en) = note.unwrap_or(item.note);
        FeatureRow {
            key: item.key.into(),
            section,
            child,
            group: matches!(item.link, Group(_)),
            available: note.is_none() && !matches!(item.link, Unavailable),
            zh: item.label.0.into(),
            en: item.label.1.into(),
            hint_zh: zh.into(),
            hint_en: en.into(),
            page,
            panel,
            choice,
            product: product.into(),
        }
    }
}

fn rows(section: i32, query: &str, expanded: &str, caps: Capabilities) -> Vec<FeatureRow> {
    let query = query.to_lowercase();
    let words = query.split_whitespace().collect::<Vec<_>>();
    let searching = !words.is_empty();
    let mut result = vec![];
    for &(category, label, items) in CATEGORIES {
        if !searching && category != section {
            continue;
        }
        for item in items.iter().filter(|item| item.visible(caps.limited)) {
            let children = if let Group(children) = item.link {
                if !searching {
                    result.push(caps.row(item, category, false));
                    if item.key != expanded {
                        continue;
                    }
                }
                children
            } else {
                std::slice::from_ref(item)
            };
            for leaf in children.iter().filter(|leaf| leaf.visible(caps.limited)) {
                let sub = leaf.key != item.key;
                let mut row = caps.row(leaf, category, sub && !searching);
                if searching {
                    let haystack = [
                        label.0,
                        label.1,
                        item.label.0,
                        item.label.1,
                        leaf.label.0,
                        leaf.label.1,
                        leaf.key,
                        &row.hint_zh,
                        &row.hint_en,
                    ]
                    .join(" ")
                    .to_lowercase();
                    // The old labels often omitted spaces around ASCII brands.
                    // "UU加速器" and "UU 加速器" should find the same guide.
                    let compact = haystack.replace(' ', "");
                    if !words.iter().all(|word| compact.contains(word)) {
                        continue;
                    }
                    row.hint_zh = format!("{} · {}", label.0, row.hint_zh).into();
                    row.hint_en = format!("{} · {}", label.1, row.hint_en).into();
                }
                result.push(row);
            }
        }
    }
    result
}

// Select only the requested product. Keep indexes into the original menu
// so AskLink's state/architecture checks and the reviewed action stay paired.
fn product_slots(product: &str, remove: bool) -> Vec<i32> {
    let mut slots: Vec<_> = REMOTE
        .iter()
        .enumerate()
        .filter_map(|(i, &(op, guide, _, _))| {
            let name = if op == "vendor-guide" {
                guide
            } else {
                op.split('-').next()?
            };
            if product == "anydesk" && name == product {
                let removal = op == "anydesk-remove" || op.starts_with("anydesk-legacy-");
                if remove != removal {
                    return None;
                }
            }
            (name == product).then_some(i as i32)
        })
        .collect();
    let first = match (product, remove) {
        ("anydesk", true) => "anydesk-remove",
        ("anydesk", false) => "anydesk-install",
        ("asklink", _) => "asklink-setup",
        _ => return slots,
    };
    slots.sort_by_key(|&i| REMOTE[i as usize].0 != first);
    slots
}

pub(super) fn bind(app: &Toolbox) {
    let directory = app.global::<Directory>();
    directory.on_label(|section, english| {
        CATEGORIES.iter().find(|c| c.0 == section).map_or_else(
            SharedString::new,
            |(_, label, _)| {
                if english {
                    label.1.into()
                } else {
                    label.0.into()
                }
            },
        )
    });
    directory.on_rows(
        |section, query, expanded, limited, sticks, triggers, loader| {
            ModelRc::new(VecModel::from(rows(
                section,
                &query,
                &expanded,
                Capabilities {
                    limited,
                    sticks,
                    triggers,
                    loader,
                },
            )))
        },
    );
    directory.on_adjacent(|rows, pos, delta| {
        if !matches!(delta, -1 | 1) {
            return -1;
        }
        let mut index = pos + delta;
        while (0..rows.row_count() as i32).contains(&index) {
            if rows
                .row_data(index as usize)
                .is_some_and(|row| row.available)
            {
                return index;
            }
            index += delta;
        }
        -1
    });
    directory.on_product_slots(|product, remove| {
        ModelRc::new(VecModel::from(product_slots(&product, remove)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_leaves_keep_category_group_order_and_do_not_overstate_support() {
        let legacy = include_str!("../../docs/legacy-execution-matrix.csv")
            .lines()
            .skip(1)
            .map(|line| line.split_once(',').unwrap().0)
            .collect::<Vec<_>>();
        assert_eq!(legacy.len(), 42);
        let caps = Capabilities {
            sticks: true,
            triggers: true,
            loader: true,
            limited: false,
        };
        let mut keys = Vec::new();
        let mut disabled = Vec::new();
        for (i, &(section, _, _)) in CATEGORIES.iter().enumerate() {
            let initial = keys.len();
            let closed = rows(section, "", "", caps);
            assert!(closed.iter().all(|row| !row.child));
            for entry in closed {
                let children = if entry.group {
                    rows(section, "", &entry.key, caps)
                        .into_iter()
                        .filter(|e| e.child)
                        .collect()
                } else {
                    vec![entry]
                };
                for row in children {
                    assert_eq!(section, row.section);
                    assert!(!row.zh.is_empty() && !row.en.is_empty());
                    assert!(!row.hint_zh.is_empty() && !row.hint_en.is_empty());
                    assert_eq!(row.available, row.page > 0);
                    if !row.available {
                        disabled.push(row.key.to_string());
                    }
                    if legacy.contains(&row.key.as_str()) {
                        keys.push(row.key.to_string());
                    }
                }
            }
            assert_eq!(keys.len() - initial, [13, 12, 7, 6, 4][i]);
        }
        assert_eq!(keys, legacy);
        assert_eq!(
            disabled,
            [
                "fix_boot",
                "install_tomoon_uninstall",
                "watt_toolkit_trust_cert",
                "uninstall_todesk"
            ]
        );
    }

    #[test]
    fn cross_category_search_keeps_groups_and_device_gates() {
        let normal = Capabilities::default();
        let search = |key| rows(16, key, "", normal);
        let find = |key| search(key).into_iter().find(|e| e.key == key).unwrap();
        for key in [
            "calibrate_joystick_stick",
            "calibrate_joystick_trigger",
            "install_plugin_store",
            "uninstall_plugin_store",
        ] {
            assert!(!find(key).available);
        }
        for (key, page, group, choice) in [
            ("install_chinese_source", 12, 2, 0),
            ("adjust_swap", 4, 0, 0),
            ("fix_disk_write_error", 4, 3, 0),
            ("fix_shared_disk", 4, 1, 0),
            ("clear_hosts_cache", 8, 1, 0),
            ("emergency_gamescope_reset", 8, 4, 2),
            ("install_decky_framegen_install", 5, 3, 4),
            ("install_yellow_duck_software", 5, 0, 3),
            ("uninstall_third_party_platform", 5, 1, 2),
            ("update_installed_apps", 12, 1, 1),
            ("uninstall_other_flatpak_apps", 12, 1, 0),
            ("watt_toolkit_uninstall", 12, 3, 2),
        ] {
            let row = find(key);
            assert_eq!(
                (row.page, row.panel, row.choice),
                (page, group, choice),
                "{key}"
            );
        }
        assert_eq!(search(" 双系统 NtFs ")[0].key, "fix_shared_disk");
        assert_eq!(search(" 兼容层 PROTON  ")[0].key, "ge_proton_manager");
        assert_eq!(search("network tools 迅游")[0].section, 17);
        assert_eq!(search("UU加速器")[0].product, "uu");
        assert!(search("no_such_tool").is_empty());
        let limited = Capabilities {
            limited: true,
            ..normal
        };
        assert!(rows(14, "watt", "", limited).is_empty());
        assert!(rows(14, "Decky", "", limited).is_empty());
        assert!(
            rows(14, "Flatpak", "", limited)
                .iter()
                .any(|row| row.section == 18)
        );
        assert_eq!(rows(16, "desktop", "", limited)[0].key, "desktop");
    }

    #[test]
    fn product_forms_route_only_their_own_existing_actions() {
        for name in ["tomoon", "todesk", "uu", "xunyou", "qiyou"] {
            let slots = product_slots(name, false);
            assert_eq!(slots.len(), 1);
            let entry = REMOTE[slots[0] as usize];
            assert_eq!((entry.0, entry.1), ("vendor-guide", name));
        }
        for (name, remove, first) in [
            ("anydesk", false, "anydesk-install"),
            ("anydesk", true, "anydesk-remove"),
            ("asklink", false, "asklink-setup"),
            ("krdc", false, "krdc-install"),
        ] {
            let slots = product_slots(name, remove);
            assert_eq!(REMOTE[slots[0] as usize].0, first);
            assert!(slots.iter().all(|&index| {
                let (op, guide, _, _) = REMOTE[index as usize];
                op.starts_with(name) || (op == "vendor-guide" && guide == name)
            }));
        }
    }
}
