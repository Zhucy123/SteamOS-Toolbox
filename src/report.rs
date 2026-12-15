//! One inspection feeds both the CLI report and desktop controls.
use std::{env, fmt::Write as _};
use steamdeck_toolbox::{
    advanced, cache, catalog, clover, decky_store, device_tools, dualboot, flatpak, gaming,
    launchers, ntfs, proton, size, system, watt, zram, zram_runtime,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum View {
    System,
    Flatpak,
    Caches,
    Manage,
    Advanced,
    Gaming,
    DeckyStore,
    Clover,
    Device,
    #[cfg(feature = "gui")]
    Library,
    #[cfg(feature = "gui")]
    Recovery,
    #[cfg(feature = "gui")]
    History,
    #[cfg(feature = "gui")]
    Software,
    #[cfg(feature = "gui")]
    ProtonSetup,
    #[cfg(feature = "gui")]
    Directory,
}

impl View {
    #[cfg(feature = "gui")]
    pub(super) fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Flatpak,
            2 => Self::Caches,
            3 => Self::Manage,
            4 => Self::Advanced,
            5 => Self::Gaming,
            6 => Self::DeckyStore,
            7 => Self::Clover,
            8 => Self::Device,
            9 => Self::Library,
            10 => Self::Recovery,
            11 => Self::History,
            12 => Self::Software,
            13 => Self::ProtonSetup,
            14..=18 => Self::Directory,
            _ => Self::System,
        }
    }
}

#[cfg(feature = "gui")]
fn device_choices() -> Vec<super::CommandChoice> {
    vec![
        super::CommandChoice {
            zh: "选择设备".into(),
            en: "Select device".into(),
            ..Default::default()
        },
        super::CommandChoice {
            zh: "手动输入".into(),
            en: "Manual input".into(),
            ..Default::default()
        },
    ]
}

// Tab indices correspond to ToolGroups in the desktop UI. The CLI keeps the
// complete bilingual report in source order regardless of selected tab.
enum Tab {
    Clients,
    Launchers,
    Graphics,
    Decky,
    Memory,
    Ntfs,
    Efi,
}

pub(super) struct Report {
    #[cfg(feature = "gui")]
    pub(super) sections: [(String, String); 4],
    #[cfg(feature = "gui")]
    tab: Option<usize>,
    #[cfg(feature = "gui")]
    pub(super) plugin_dirs: (Vec<String>, Vec<String>),
    #[cfg(feature = "gui")]
    pub(super) decky_releases: Vec<super::CommandChoice>,
    #[cfg(feature = "gui")]
    pub(super) swaps: Vec<super::CommandChoice>,
    #[cfg(feature = "gui")]
    pub(super) volumes: Vec<super::CommandChoice>,
    #[cfg(feature = "gui")]
    pub(super) partitions: Vec<super::CommandChoice>,
    #[cfg(feature = "gui")]
    pub(super) device: String,
    #[cfg(feature = "gui")]
    pub(super) specs: String,
    pub(super) failed: bool,
    pub(super) asklink_state: &'static str,
    pub(super) zh: String,
    pub(super) en: String,
    #[cfg(feature = "gui")]
    pub(super) clover_mounts: Vec<&'static str>,
    #[cfg(feature = "gui")]
    pub(super) clover_vendor_mounts: Vec<&'static str>,
    #[cfg(feature = "gui")]
    pub(super) clover_install_mounts: Vec<&'static str>,
    #[cfg(feature = "gui")]
    pub(super) clover_primary_targets: Vec<String>,
}

impl Report {
    fn new() -> Self {
        Self {
            #[cfg(feature = "gui")]
            sections: Default::default(),
            #[cfg(feature = "gui")]
            tab: None,
            #[cfg(feature = "gui")]
            plugin_dirs: Default::default(),
            #[cfg(feature = "gui")]
            decky_releases: Vec::new(),
            #[cfg(feature = "gui")]
            swaps: device_choices(),
            #[cfg(feature = "gui")]
            volumes: device_choices(),
            #[cfg(feature = "gui")]
            partitions: device_choices(),
            #[cfg(feature = "gui")]
            device: String::new(),
            #[cfg(feature = "gui")]
            specs: String::new(),
            failed: false,
            asklink_state: "unavailable",
            zh: String::new(),
            en: String::new(),
            #[cfg(feature = "gui")]
            clover_mounts: vec!["[ EFI ]"],
            #[cfg(feature = "gui")]
            clover_vendor_mounts: vec!["[ EFI ]"],
            #[cfg(feature = "gui")]
            clover_install_mounts: vec!["[ EFI ]"],
            #[cfg(feature = "gui")]
            clover_primary_targets: vec!["[ EFI · PARTUUID ]".into()],
        }
    }
    fn section(&mut self, tab: Tab) {
        #[cfg(feature = "gui")]
        {
            self.tab = Some(match tab {
                Tab::Clients | Tab::Memory => 0,
                Tab::Launchers | Tab::Ntfs => 1,
                Tab::Graphics | Tab::Efi => 2,
                Tab::Decky => 3,
            });
        }
        #[cfg(not(feature = "gui"))]
        let _ = tab;
    }

    fn line(&mut self, zh: impl std::fmt::Display, en: impl std::fmt::Display) {
        let _ = writeln!(&mut self.zh, "{zh}");
        let _ = writeln!(&mut self.en, "{en}");
        #[cfg(feature = "gui")]
        if let Some(index) = self.tab {
            let (local, english) = &mut self.sections[index];
            let _ = writeln!(local, "{zh}");
            let _ = writeln!(english, "{en}");
        }
    }

    // A single metadata fetch supplies both the CLI listing and the desktop picker.
    fn decky_catalogue(&mut self, plugins: Vec<decky_store::Plugin>) {
        use std::collections::HashMap;
        let mut ids = HashMap::new();
        for plugin in &plugins {
            *ids.entry(plugin.id).or_insert(0) += 1;
        }
        self.line(
            "官方商店可识别版本 · 格式 ID@版本#你的插件目录名",
            "Official store releases · use ID@VERSION#YOUR-FOLDER",
        );
        for p in plugins {
            if p.requires_root() || ids[&p.id] != 1 {
                continue;
            }
            let mut names = HashMap::new();
            for release in &p.versions {
                *names.entry(release.name.as_str()).or_insert(0) += 1;
            }
            let versions = p
                .versions
                .iter()
                .filter(|v| {
                    names[v.name.as_str()] == 1 && !v.name.contains(['@', '#']) && v.downloadable()
                })
                .take(4)
                .map(|v| v.name.as_str())
                .collect::<Vec<_>>();
            if versions.is_empty() {
                continue;
            }
            let row = format!("#{} · {} · {}", p.id, p.name, versions.join(", "));
            self.line(&row, &row);
            #[cfg(feature = "gui")]
            for version in versions {
                let label = format!("{} · {version} · #{}", p.name, p.id);
                self.decky_releases.push(super::CommandChoice {
                    target: format!("{}@{version}", p.id).into(),
                    zh: label.as_str().into(),
                    en: label.into(),
                    ..Default::default()
                });
            }
        }
    }
    fn field(&mut self, zh: &str, en: &str, value: Option<String>) {
        match value {
            Some(v) => self.line(format!("{zh}：{v}"), format!("{en}: {v}")),
            None => self.line(format!("{zh}：未知"), format!("{en}: unknown")),
        }
    }
}

#[cfg(feature = "gui")]
pub(super) fn filter_decky(
    rows: slint::ModelRc<super::CommandChoice>,
    query: slint::SharedString,
) -> slint::ModelRc<super::CommandChoice> {
    use slint::ModelExt;
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return rows;
    }
    slint::ModelRc::new(rows.filter(move |row| row.en.to_lowercase().contains(&query)))
}

fn report_special_tools(out: &mut Report) {
    if system::BuildArchitecture::current().allows_platform_tools() {
        let (zh, en) = match watt::inspect() {
            watt::Status::Missing => ("未安装", "not installed"),
            watt::Status::Active => ("已安装", "installed"),
            watt::Status::Parked => ("已移出", "parked"),
            watt::Status::Unknown => ("状态未知", "unrecognized state"),
        };
        out.line(format!("Watt Toolkit：{zh}"), format!("Watt Toolkit: {en}"));
        use steamdeck_toolbox::asklink::{self, State};
        let (state, zh, en) = match asklink::availability() {
            State::Empty => ("empty", "未暂存", "no staged files"),
            State::Staged => (
                "staged",
                "有暂存目录，待校验",
                "stage present, verification required",
            ),
            State::Installed => (
                "installed",
                "已安装到应用菜单，打开前校验",
                "menu installed, verification required before launch",
            ),
            State::Parked => ("parked", "已移出，待校验", "parked, verification required"),
            State::Unavailable => (
                "unavailable",
                "目录不可用或有冲突",
                "unavailable or conflicting directories",
            ),
        };
        out.asklink_state = state;
        out.line(
            format!("AskLink 4.4.2.6：{zh}"),
            format!("AskLink 4.4.2.6: {en}"),
        );
    }
}

pub(super) fn report(view: View) -> Report {
    let mut out = Report::new();
    let platform_tools = system::BuildArchitecture::current().allows_platform_tools();
    if !platform_tools && matches!(view, View::Clover | View::DeckyStore | View::Gaming) {
        out.line(
            "此架构的试用构建不提供此平台功能。",
            "This feature is unavailable in this architecture preview.",
        );
        return out;
    }
    match view {
        #[cfg(feature = "gui")]
        View::Library | View::Recovery | View::History | View::ProtonSetup | View::Directory => {}
        #[cfg(feature = "gui")]
        View::Software => report_special_tools(&mut out),
        View::System => {
            let info = system::inspect();
            #[cfg(feature = "gui")]
            {
                out.device = info.display_name().into();
                out.specs = [
                    info.os.clone(),
                    info.version.clone(),
                    Some(env::consts::ARCH.to_owned()),
                    info.memory.map(size),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  ·  ");
            }
            out.field("操作系统", "Operating system", info.os);
            out.field("发行版 ID", "Distribution ID", info.os_id);
            out.field("系统版本", "OS version", info.version);
            let (os_zh, os_en) = match info.host_os {
                system::HostOs::SteamOs => (
                    "SteamOS（按设备能力启用功能）",
                    "SteamOS (features depend on device capabilities)",
                ),
                system::HostOs::OtherLinux => (
                    "其他 Linux（非主要验收目标）",
                    "Other Linux (not a primary acceptance target)",
                ),
                system::HostOs::Unknown => ("无法确认发行版", "Distribution unknown"),
            };
            out.line(
                format!("适配目标：{os_zh}"),
                format!("Compatibility: {os_en}"),
            );
            out.field("厂商", "Vendor", info.vendor);
            let (hw_zh, hw_en) = match info.family {
                system::DeviceFamily::SteamDeck => ("Steam Deck", "Steam Deck"),
                system::DeviceFamily::Other => ("通用设备", "General hardware"),
                system::DeviceFamily::Unknown => ("无法确认设备系列", "Device family unknown"),
            };
            out.line(
                format!("设备系列：{hw_zh}"),
                format!("Device family: {hw_en}"),
            );
            out.field("硬件", "Device", info.device);
            out.field(
                "构建架构",
                "Build architecture",
                Some(env::consts::ARCH.to_owned()),
            );
            if !info.build_architecture.allows_platform_tools() {
                out.line(
                    "非 x86_64 试用：仅开放基础检查和通用软件管理。",
                    "Non-x86_64 preview: basic reports and general software management only.",
                );
            }
            out.field("内核", "Kernel", info.kernel);
            out.field("总内存", "Installed memory", info.memory.map(size));
            match info.root_readonly {
                Some(true) => out.line("根挂载：只读", "Root mount: read-only"),
                Some(false) => out.line("根挂载：可写", "Root mount: writable"),
                None => out.line("根挂载：未知", "Root mount: unknown"),
            }
        }
        View::Flatpak => {
            let inventory = flatpak::installed();
            out.failed = matches!(
                inventory,
                flatpak::Status::TimedOut | flatpak::Status::Failed
            );
            match inventory {
                flatpak::Status::Available(apps) => {
                    out.line(
                        format!("找到 {} 个已安装应用（按安装位置分别计数）\n", apps.len()),
                        format!(
                            "{} installed applications (each installation counted separately)\n",
                            apps.len()
                        ),
                    );
                    for app in apps {
                        let label = if app.name.is_empty() {
                            &app.id
                        } else {
                            &app.name
                        };
                        let row = format!(
                            "{label}\n{}  ·  {}  ·  {}\n",
                            app.id,
                            if app.version.is_empty() {
                                "—"
                            } else {
                                &app.version
                            },
                            app.installation
                        );
                        out.line(&row, &row);
                    }
                }
                flatpak::Status::Missing => out.line(
                    "本机没有 Flatpak 命令，其他页面仍可使用。",
                    "Flatpak is not installed. The other views still work.",
                ),
                flatpak::Status::TimedOut => out.line(
                    "读取 Flatpak 清单超时。",
                    "Timed out reading the Flatpak inventory.",
                ),
                flatpak::Status::Failed => out.line(
                    "Flatpak 清单读取失败或数据不完整，请检查后刷新。",
                    "Flatpak inventory failed or was incomplete. Check Flatpak and refresh.",
                ),
            }
        }
        View::DeckyStore => match decky_store::catalogue() {
            Ok(plugins) => out.decky_catalogue(plugins),
            Err(e) => out.line(
                format!("无法读取官方插件目录：{e}"),
                format!("Official catalogue unavailable: {e}"),
            ),
        },
        View::Gaming => {
            #[cfg(feature = "gui")]
            {
                out.plugin_dirs = steamdeck_toolbox::decky::local_folders();
            }
            out.section(Tab::Graphics);
            let lossless = cache::lossless_scaling();
            out.line(
                format!("Lossless Scaling：Steam 记录 {}、已安装 {}、找到 Lossless.dll {}。这些是本机记录，不核验许可。", lossless.registered, lossless.fully_installed, lossless.dll_present),
                format!("Lossless Scaling: {} Steam records, {} installed, {} with Lossless.dll. Local evidence only; Steam ownership is not verified.", lossless.registered, lossless.fully_installed, lossless.dll_present),
            );

            out.line("LSFG-VK：另选 Flatpak Steam 图形扩展。需要用户已安装 Lossless Scaling 并自行配置；此入口不是 Decky 插件。", "LSFG-VK: separate Flatpak Steam graphics extension. Requires your own installed Lossless Scaling and profile configuration; not a Decky plugin.");

            out.section(Tab::Launchers);
            for vendor in launchers::Vendor::ALL {
                let name = vendor.name();
                let (zh, en) = match launchers::inspect(vendor) {
                    Ok(launchers::Installed::Ready) => ("已安装", "Installed"),
                    Ok(launchers::Installed::Partial) => {
                        ("存在未完成的独立前缀", "Partial dedicated prefix")
                    }
                    Ok(launchers::Installed::Parked) => {
                        ("已移入可恢复备份", "Parked in a reversible backup")
                    }
                    Ok(launchers::Installed::None) => ("未安装", "Not installed"),
                    Err(_) => ("状态无法确认", "State unavailable"),
                };
                out.line(
                    format!("{name} 官方启动器：{zh}"),
                    format!("Official {name} launcher: {en}"),
                );
            }
            let flatpaks = flatpak::installed();
            for entry in gaming::Entry::ALL {
                let name = entry.name();
                if let Some((client, id)) = entry.client() {
                    out.section(Tab::Clients);
                    let found = match &flatpaks {
                        flatpak::Status::Available(apps) if apps.iter().any(|app| app.id == id) => {
                            ("已安装", "Installed")
                        }
                        flatpak::Status::Available(_) => ("未安装", "Not installed"),
                        _ => ("安装状态未知", "Installation status unavailable"),
                    };
                    out.line(
                        format!("{name} → {client} · {}", found.0),
                        format!("{name} → {client} · {}", found.1),
                    );
                } else {
                    out.section(Tab::Decky);
                    let info = gaming::decky();
                    let state = if info.loader_present {
                        (
                            "找到加载器文件，运行状态未检查",
                            "Loader file found; service not checked",
                        )
                    } else if info.available {
                        (
                            "找到 homebrew 目录，未找到常见加载器文件",
                            "Homebrew directory found; loader file not found",
                        )
                    } else {
                        (
                            "未找到常见安装目录",
                            "Default installation directory not found",
                        )
                    };
                    out.line(
                        format!("\n{name} · {}", state.0),
                        format!("\n{name} · {}", state.1),
                    );
                    for (plugin, version) in info.plugins {
                        let row = format!("  {plugin}  {}", version.unwrap_or_default());
                        out.line(&row, &row);
                    }
                    if info.skipped != 0 {
                        out.line(
                            format!("  有 {} 个插件条目未能读取", info.skipped),
                            format!("  {} plugin entries not read", info.skipped),
                        );
                    }
                }
                out.line(entry.guide(), entry.guide());
            }
        }
        View::Device => {
            let info = system::inspect();
            if device_tools::Calibration::allowed_on(info.host_os, info.family) {
                for (zh, en, op) in [
                    (
                        "摇杆校准",
                        "Thumbstick calibration",
                        device_tools::Calibration::Thumbsticks,
                    ),
                    (
                        "扳机校准",
                        "Trigger calibration",
                        device_tools::Calibration::Triggers,
                    ),
                ] {
                    if op.available() {
                        out.line(
                            format!("{zh}：可打开原厂工具"),
                            format!("{en}: built-in calibration available"),
                        );
                    } else {
                        out.line(
                            format!("{zh}：缺少设备自带工具或 Konsole"),
                            format!("{en}: built-in tool or Konsole unavailable"),
                        );
                    }
                }
            } else {
                out.line("Valve 的内置校准仅适用于运行 SteamOS 的 Steam Deck。", "Valve’s built-in calibration is only available on a Steam Deck running SteamOS.");
            }
            out.line(
                "系统 hosts 清理和恢复需核对并通过系统授权。导出草稿不改系统文件。不清理 DNS 缓存。",
                "System hosts cleanup and restore require review and system authorization. Draft export leaves the file alone. Neither flushes DNS.",
            );
        }
        View::Clover => {
            out.line("Clover 引导设置", "Clover boot settings");
            #[cfg(feature = "gui")]
            for target in clover::install_targets() {
                out.clover_install_mounts.push(target.mount);
                if target.secondary {
                    out.clover_vendor_mounts.push(target.mount);
                }
                if let Some(partition) = target.primary_partition {
                    out.clover_primary_targets
                        .push(format!("{}|{partition}", target.mount));
                }
            }
            match clover::inspect() {
                Ok(items) if !items.is_empty() => for item in items {
                    let (zh, en) = if item.settings_writable {
                        #[cfg(feature = "gui")]
                        out.clover_mounts.push(item.mount);
                        ("找到配置 · 可写", "Configuration found · directory writable")
                    } else if item.config {
                        ("找到配置 · 只读", "Configuration found · read only")
                    } else {
                        ("未找到可读配置", "No readable configuration")
                    };
                    out.line(format!("{}：{zh}", item.mount), format!("{}: {en}", item.mount));
                },
                _ => out.line("未识别可访问的标准 VFAT 挂载点。也可使用已验证的 clover- 备份。", "No accessible standard VFAT mount. An existing verified clover- backup can also be used."),
            }
            out.line("安装前请先备份 EFI 文件。只在已验证的可写分区上安装、更新或撤销 Clover，确认后才执行。", "Back up EFI files first. Install, update or undo Clover only on a verified writable target, after confirmation.");
            out.line(
                "UEFI 启动顺序（只读；未验证能否启动）",
                "UEFI boot order (read-only; bootability not verified)",
            );
            use clover::firmware::Loader;
            match clover::firmware::inspect() {
                Ok(inventory) => {
                    let boot_id = |id: Option<u16>| {
                        id.map_or_else(|| "-".into(), |id| format!("Boot{id:04X}"))
                    };
                    let current = boot_id(inventory.current);
                    let next = boot_id(inventory.next);
                    out.line(
                        format!("本次启动：{current} · 一次性启动：{next}"),
                        format!("Current boot: {current} · One-time boot: {next}"),
                    );
                    for (position, entry) in inventory.ordered.iter().enumerate() {
                        let id = format!("{}. Boot{:04X}", position + 1, entry.id);
                        match &entry.option {
                            Some(info) => {
                                let (loader_zh, loader_en) = match info.loader {
                                    Loader::Clover => ("Clover", "Clover"),
                                    Loader::Windows => ("Windows", "Windows"),
                                    Loader::SteamOs => ("SteamOS", "SteamOS"),
                                    Loader::Fallback => ("通用引导", "Fallback loader"),
                                    Loader::Other => ("其他引导", "Other loader"),
                                };
                                let (state_zh, state_en) = if info.active {
                                    ("启用", "active")
                                } else {
                                    ("停用", "inactive")
                                };
                                let part = info.partition_id.as_deref().unwrap_or("-");
                                out.line(
                                    format!("{id} · {loader_zh} · {state_zh} · PARTUUID {part}"),
                                    format!("{id} · {loader_en} · {state_en} · PARTUUID {part}"),
                                );
                            }
                            None => out.line(
                                format!("{id} · 无法读取或识别"),
                                format!("{id} · Unreadable or unsupported"),
                            ),
                        }
                    }
                }
                Err(_) => out.line(
                    "当前无法读取稳定的 UEFI 启动顺序；未改动固件。",
                    "No stable UEFI boot order is readable; firmware was not changed.",
                ),
            }
        }
        View::Advanced => {
            out.section(Tab::Memory);
            let memory = zram_runtime::MemoryReport::read().ok();
            let bytes = |kib: u64| size(kib.saturating_mul(1024));
            if let Some(m) = &memory {
                let ram = format!("{} / {}", bytes(m.available_kib), bytes(m.total_kib));
                let swap = format!("{} / {}", bytes(m.swap_used_kib), bytes(m.swap_total_kib));
                out.line(
                    format!("内存 · 可用 / 总量   {ram}"),
                    format!("RAM · available / total   {ram}"),
                );
                out.line(
                    format!("Swap · 已用 / 总量   {swap}"),
                    format!("Swap · used / total   {swap}"),
                );
            } else {
                out.line(
                    "无法核实内存和 Swap 用量。",
                    "Memory and swap usage unavailable.",
                );
            }

            // Only detected devices or a valid session receipt may be selected.
            #[cfg(feature = "gui")]
            out.swaps.truncate(1);
            match zram_runtime::report_devices() {
                Err(_) => out.line("无法读取 ZRAM 状态。", "Cannot read ZRAM status."),
                Ok(devices) if devices.is_empty() => {
                    out.line("未检测到 ZRAM 设备。", "No ZRAM device detected.")
                }
                Ok(devices) => {
                    for device in devices {
                        let op = device.preview(memory.as_ref());
                        let (zh, en) = match (device.used_kib, op) {
                            (Some(0), Some("zram-pause")) => {
                                ("未使用，可以暂停".into(), "Unused, pause available".into())
                            }
                            (Some(0), _) => (
                                "内存不足或状态未知，无法暂停".into(),
                                "Low or unknown RAM, pause unavailable".into(),
                            ),
                            (Some(kib), _) => {
                                let used = bytes(kib);
                                (
                                    format!("已用 {used}，无法暂停"),
                                    format!("{used} used, pause unavailable"),
                                )
                            }
                            (None, Some("zram-resume")) => (
                                "有本次会话暂停记录".into(),
                                "Session pause record found".into(),
                            ),
                            (None, _) => (
                                "未启用，无暂停记录".into(),
                                "Inactive, no pause record".into(),
                            ),
                        };
                        let zh = format!("{} · {zh}", device.name);
                        let en = format!("{} · {en}", device.name);
                        out.line(&zh, &en);
                        #[cfg(feature = "gui")]
                        out.swaps.push(super::CommandChoice {
                            target: device.name.into(),
                            op: op.unwrap_or_default().into(),
                            zh: zh.into(),
                            en: en.into(),
                        });
                    }
                }
            }
            let low = zram::Profile::Conservative.cap_mib() / 1024;
            let high = zram::Profile::Balanced.cap_mib() / 1024;
            out.line(
                format!("ZRAM 取内存的一半，保守上限 {low} GiB，均衡上限 {high} GiB。导出草稿不会修改设置。"),
                format!("ZRAM uses half of RAM, capped at {low} GiB (conservative) or {high} GiB (balanced). Draft export changes no settings."),
            );
            out.line(
                "开机配置需系统授权。磁盘 Swap 先准备文件，再单独登记开机启用。不会自动重启。",
                "Boot settings require system authorization. Prepare disk swap first and register it separately. No automatic reboot.",
            );
            out.section(Tab::Efi);
            let windows = dualboot::inspect();
            let (zh, en) = match windows {
                dualboot::State::MountedLoader => (
                    "已找到挂载 EFI 上的 Windows 引导文件",
                    "Found Windows boot loader on a mounted EFI partition",
                ),
                dualboot::State::FirmwareEntry => (
                    "固件顺序中有 Windows 引导项，未验证能否启动",
                    "Windows firmware entry is present; bootability unverified",
                ),
                dualboot::State::NotDetected => (
                    "固件顺序未发现 Windows 引导",
                    "No Windows loader detected in firmware order",
                ),
                dualboot::State::Unavailable => (
                    "无法确认 Windows 引导状态",
                    "Windows boot status unavailable",
                ),
            };
            out.line(zh, en);
            let volumes = ntfs::discover();
            let status = advanced::inspect_with_volumes(volumes.as_deref().ok());
            match clover::inspect() {
                Ok(paths) if paths.is_empty() => out.line(
                    "常见位置没有已挂载的 VFAT 引导分区。",
                    "No VFAT volume is mounted at a standard EFI path.",
                ),
                Ok(paths) => {
                    for p in paths {
                        let (zh, en) = match (p.readable, p.loader, p.config) {
                            (true, true, true) => {
                                ("找到两个 Clover 文件", "Both Clover files found")
                            }
                            (true, _, _) => {
                                ("Clover 文件不齐全", "One or more Clover files missing")
                            }
                            _ => (
                                "Clover 目录不存在或不可读",
                                "Clover directory absent or unreadable",
                            ),
                        };
                        out.line(format!("{} · {zh}", p.mount), format!("{} · {en}", p.mount));
                    }
                }
                Err(_) => out.line(
                    "无法读取 EFI 挂载诊断。",
                    "EFI mount diagnostics unavailable.",
                ),
            }
            out.section(Tab::Ntfs);
            match volumes {
                Ok(volumes) if volumes.is_empty() => out.line(
                    "未找到可识别的 NTFS 分区。",
                    "No identifiable NTFS partitions found.",
                ),
                Ok(volumes) => {
                    let mounts = std::fs::read_to_string("/proc/self/mountinfo").ok();
                    let fstab = std::fs::read_to_string("/etc/fstab").ok();
                    for v in volumes {
                        let mode = mounts.as_deref().and_then(|m| v.mount_mode(m));
                        let (zh, en) = match (v.mounted(), mode) {
                            (false, _) => ("未挂载", "Not mounted"),
                            (_, Some("rw")) => ("读写挂载", "Mounted read/write"),
                            (_, Some("ro")) => ("只读挂载", "Mounted read-only"),
                            _ => ("已挂载，模式未知", "Mounted, mode unknown"),
                        };
                        let (cfg_zh, cfg_en) = match fstab.as_deref().map(|text| v.configured(text))
                        {
                            Some(true) => ("fstab 已登记", "Listed in fstab"),
                            Some(false) => ("未匹配到 fstab 条目", "No matching fstab entry"),
                            None => ("fstab 未知", "fstab unavailable"),
                        };
                        let name = v.display_name();
                        let free_zh = v
                            .fsavail
                            .map(|n| format!(" · 可用 {}", size(n)))
                            .unwrap_or_default();
                        let free_en = v
                            .fsavail
                            .map(|n| format!(" · {} free", size(n)))
                            .unwrap_or_default();
                        out.line(
                            format!("{name} · {zh} · {cfg_zh}{free_zh}"),
                            format!("{name} · {en} · {cfg_en}{free_en}"),
                        );
                        // Preserve the CLI selector format. On the desktop it
                        // belongs in the picker and the confirmation, not the summary.
                        let id = format!("NTFS · {} · {}", v.name(), v.uuid());
                        let _ = writeln!(out.zh, "{id} · {zh}");
                        let _ = writeln!(out.en, "{id} · {en}");
                        #[cfg(feature = "gui")]
                        let choice = super::CommandChoice {
                            target: v.uuid().into(),
                            op: if v.mounted() { "mounted" } else { "unmounted" }.into(),
                            zh: format!("{name} · {zh} · {}", v.uuid()).into(),
                            en: format!("{name} · {en} · {}", v.uuid()).into(),
                        };
                        #[cfg(feature = "gui")]
                        out.volumes.push(choice.clone());
                        if let Some(partition) = v.partuuid().and_then(|part| {
                            steamdeck_toolbox::ntfs::gpt_capture_selector(part, v.uuid())
                        }) {
                            let _ = writeln!(out.zh, "引导扇区备份选择：{partition}");
                            let _ = writeln!(out.en, "Boot-sector capture selector: {partition}");
                            #[cfg(feature = "gui")]
                            out.partitions.push(super::CommandChoice {
                                target: partition.into(),
                                ..choice
                            });
                        }
                    }
                }
                Err(_) => out.line(
                    "无法读取 NTFS 分区列表（需要可用的 lsblk）。",
                    "NTFS list unavailable (requires working lsblk).",
                ),
            }
            out.section(Tab::Memory);
            if zram::generator_present() {
                out.line(
                    "系统路径找到 zram-generator。",
                    "zram-generator found in a standard system path.",
                );
            } else {
                out.line("常见系统路径未找到 zram-generator。草稿仍可导出，不会自动安装。", "zram-generator not found at standard paths. Draft export is available; nothing is installed.");
            }
            let state = |detected| {
                if detected {
                    ("检测到", "Detected")
                } else {
                    ("未检测到", "Not detected")
                }
            };
            for (tab, zh, en, v) in [
                (Tab::Efi, "UEFI 启动", "UEFI boot", status.uefi),
                (
                    Tab::Efi,
                    "可见 EFI 变量",
                    "Visible EFI variables",
                    status.efi_variables,
                ),
                (Tab::Memory, "ZRAM 设备", "ZRAM device", status.zram),
            ] {
                out.section(tab);
                let (vzh, ven) = state(v);
                out.line(format!("{zh}：{vzh}"), format!("{en}: {ven}"));
            }
            for (tab, zh, en, count) in [
                (
                    Tab::Memory,
                    "活动 Swap 文件",
                    "Active swap files",
                    status.swap_files,
                ),
                (
                    Tab::Memory,
                    "活动 Swap 分区（含 ZRAM）",
                    "Active swap partitions (including ZRAM)",
                    status.swap_partitions,
                ),
                (
                    Tab::Ntfs,
                    "已挂载 NTFS",
                    "Mounted NTFS filesystems",
                    status.mounted_ntfs,
                ),
                (
                    Tab::Ntfs,
                    "fstab 中的 NTFS 条目",
                    "NTFS entries in fstab",
                    status.configured_ntfs,
                ),
            ] {
                out.section(tab);
                out.field(zh, en, count.map(|n| n.to_string()));
            }
            out.line(
                "\n读写挂载不代表文件可写。请检查游戏库的可用空间和目录权限。只读挂载时，请先在 Windows 中检查磁盘并完整关机。",
                "\nA read/write mount does not guarantee file access. Check free space and library permissions. For a read-only mount, check the volume in Windows and shut it down fully.",
            );
        }
        View::Manage => {
            report_special_tools(&mut out);
            if platform_tools {
                for target in proton::SteamTarget::ALL {
                    out.line(
                        format!("Proton 兼容层 · {}", target.label(false)),
                        format!("Proton compatibility tools · {}", target.label(true)),
                    );
                    match proton::installed(target) {
                        Ok(versions) if versions.is_empty() => {
                            out.line("未找到已安装版本。", "No installed version found.")
                        }
                        Ok(versions) => {
                            for (tag, managed) in versions {
                                out.line(
                                    format!(
                                        "{tag} · {}",
                                        if managed {
                                            "工具箱安装"
                                        } else {
                                            "外部安装"
                                        }
                                    ),
                                    format!(
                                        "{tag} · {}",
                                        if managed { "managed" } else { "external" }
                                    ),
                                );
                            }
                        }
                        Err(e) => out.line(&e, &e),
                    }
                    match proton::parked_external(target) {
                        Ok(parked) => {
                            for name in parked {
                                out.line(
                                    format!("{name} · 外部安装（已移出）"),
                                    format!("{name} · external (parked)"),
                                );
                            }
                        }
                        Err(e) => out.line(&e, &e),
                    }
                }
            }
            out.line(
                "\nFlatpak 应用目录（应用 ID 可用于安装）",
                "\nFlatpak catalog (use an exact application ID)",
            );
            for (zh, en, id) in catalog::APPS {
                out.line(format!("{zh}   {id}"), format!("{en}   {id}"));
            }
        }
        View::Caches => {
            let result = cache::scan();
            if result.libraries.is_empty() {
                out.line(
                    "未在常见位置找到 Steam 游戏库。",
                    "No Steam library was found in the usual locations.",
                );
            } else {
                out.line(
                    format!(
                        "检测到 {} 个游戏库 · 显示文件逻辑大小，不是可回收空间。\n",
                        result.libraries.len()
                    ),
                    format!(
                        "{} Steam libraries · logical file sizes, not reclaimable disk space.\n",
                        result.libraries.len()
                    ),
                );
            }
            for library in result.libraries {
                let path = library.steamapps.display();
                out.line(&path, &path);
                let shaders = size(library.shaders.bytes);
                let compat = size(library.compat.bytes);
                out.line(
                    format!("  着色器缓存：{shaders}"),
                    format!("  Shader cache: {shaders}"),
                );
                out.line(
                    format!("  Proton 兼容数据：{compat}"),
                    format!("  Proton compatdata: {compat}"),
                );
                for ((ids, more), zh, en) in
                    steamdeck_toolbox::maintenance::parked_ids(&library.steamapps)
                        .into_iter()
                        .zip([
                            ("已备份着色器", "Parked shader caches"),
                            ("已备份兼容前缀", "Parked compatibility prefixes"),
                        ])
                        .map(|(result, (zh, en))| (result, zh, en))
                {
                    if !ids.is_empty() {
                        let ids = ids
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(", ");
                        let suffix = if more { " …" } else { "" };
                        out.line(
                            format!("  {zh}：{ids}{suffix}"),
                            format!("  {en}: {ids}{suffix}"),
                        );
                    }
                }
                let skipped = library
                    .shaders
                    .skipped
                    .saturating_add(library.compat.skipped);
                if skipped != 0 {
                    out.line(
                        format!("  跳过 {skipped} 个链接或无法读取的项目"),
                        format!("  Skipped {skipped} links or unreadable entries"),
                    );
                }
                out.line("", "");
            }
            if result.undiscoverable != 0 {
                out.line(
                    format!(
                        "有 {} 个游戏库条目或索引不可读，结果可能不完整。",
                        result.undiscoverable
                    ),
                    format!(
                        "{} library entries or indexes were unavailable; results may be partial.",
                        result.undiscoverable
                    ),
                );
            }
        }
    }
    out
}

#[cfg(all(test, feature = "gui"))]
mod decky_tests {
    use super::*;
    use serde_json::json;
    use slint::Model;

    #[test]
    fn tab_reports_separate_their_status_and_keep_the_cli_complete() {
        let mut report = Report::new();
        for (tab, label) in [
            (Tab::Efi, "EFI"),
            (Tab::Memory, "RAM"),
            (Tab::Ntfs, "NTFS"),
            (Tab::Memory, "Swap"),
        ] {
            report.section(tab);
            report.line(label, label);
        }
        assert_eq!(report.sections[0].0, "RAM\nSwap\n");
        assert_eq!(report.sections[1].1, "NTFS\n");
        assert_eq!(report.sections[2].0, "EFI\n");
        assert_eq!(report.en, "EFI\nRAM\nNTFS\nSwap\n");
    }

    #[test]
    fn decky_picker_uses_only_unambiguous_downloadable_releases() {
        let release = |version: &str| json!({"name": version, "hash": "a".repeat(64)});
        let plugins = serde_json::from_value(json!([
            {"id": 10, "name": "Example", "versions": [
                release("2.0"), release("1.2"), release("1.2"), release("1@2"), release("1#2"),
                {"name":"bad", "hash":"invalid"}
            ]},
            {"id": 11, "name": "Root", "tags": ["ROOT"], "versions": [release("1.0")]},
            {"id": 12, "name": "First", "versions": [release("1.0")]},
            {"id": 12, "name": "Second", "versions": [release("1.1")]},
            {"id": 13, "name": "Other", "versions": [release("1.0")]}
        ]))
        .unwrap();
        let mut report = Report::new();
        report.decky_catalogue(plugins);
        assert!(report.en.contains("#10 · Example · 2.0"));
        let rows = slint::ModelRc::new(slint::VecModel::from(report.decky_releases));
        assert_eq!(rows.row_count(), 2);
        let matches = filter_decky(rows.clone(), "eXAMple".into());
        assert_eq!(matches.row_count(), 1);
        let selected = matches.row_data(0).unwrap();
        assert_eq!(selected.target, "10@2.0");
        assert_eq!(filter_decky(rows, "1.0".into()).row_count(), 1);
        for op in ["decky-store-install", "decky-store-update"] {
            let target = format!("{}#TestFolder", selected.target);
            assert!(decky_store::Request::parse(op, &target).is_ok());
            assert!(decky_store::Request::parse(op, "10@2.0#../unsafe").is_err());
        }
    }
}
