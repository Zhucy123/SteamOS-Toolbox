use std::sync::atomic::AtomicBool;
use std::{env, fmt::Write as _, process::ExitCode};
use steamdeck_toolbox::{
    actions::Action, advanced, cache, catalog, clover, decky_retirement, decky_status, decky_store,
    device_tools, dualboot, flatpak, gaming, launchers, ntfs, proton, size, system, watt, zram,
    zram_runtime,
};

#[derive(Clone, Copy)]
enum View {
    System,
    Flatpak,
    Caches,
    Manage,
    Advanced,
    Gaming,
    DeckyStore,
    Clover,
    Device,
}

impl View {
    #[cfg(feature = "gui")]
    fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Flatpak,
            2 => Self::Caches,
            3 => Self::Manage,
            4 => Self::Advanced,
            5 => Self::Gaming,
            6 => Self::DeckyStore,
            7 => Self::Clover,
            8 => Self::Device,
            _ => Self::System,
        }
    }
}

struct Report {
    asklink_state: &'static str,
    zh: String,
    en: String,
    #[cfg(feature = "gui")]
    clover_mounts: Vec<slint::SharedString>,
    #[cfg(feature = "gui")]
    clover_vendor_mounts: Vec<slint::SharedString>,
}

impl Report {
    fn new() -> Self {
        Self {
            asklink_state: "unavailable",
            zh: String::new(),
            en: String::new(),
            #[cfg(feature = "gui")]
            clover_mounts: vec!["[ EFI ]".into()],
            #[cfg(feature = "gui")]
            clover_vendor_mounts: vec!["[ EFI ]".into()],
        }
    }
    fn line(&mut self, zh: impl std::fmt::Display, en: impl std::fmt::Display) {
        let _ = writeln!(&mut self.zh, "{zh}");
        let _ = writeln!(&mut self.en, "{en}");
    }
    fn field(&mut self, zh: &str, en: &str, value: Option<String>) {
        match value {
            Some(v) => self.line(format!("{zh}：{v}"), format!("{en}: {v}")),
            None => self.line(format!("{zh}：未知"), format!("{en}: unknown")),
        }
    }
}

fn report(view: View) -> Report {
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
        View::System => {
            let info = system::inspect();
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
                system::DeviceFamily::Other => ("非 Steam Deck 设备", "Non-Steam Deck device"),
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
        View::Flatpak => match flatpak::installed() {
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
                "无法读取 Flatpak 清单，请检查 Flatpak 是否正常。",
                "Could not read the Flatpak inventory. Check your Flatpak installation.",
            ),
        },
        View::DeckyStore => match decky_store::catalogue() {
            Ok(plugins) => {
                out.line(
                    "官方商店可识别版本 · 格式 ID@版本#你的插件目录名",
                    "Official store releases · use ID@VERSION#YOUR-FOLDER",
                );
                for p in plugins {
                    if p.requires_root() {
                        continue;
                    }
                    let versions = p
                        .versions
                        .iter()
                        .filter(|v| v.downloadable())
                        .take(4)
                        .map(|v| v.name.as_str())
                        .collect::<Vec<_>>();
                    if !versions.is_empty() {
                        let row = format!("#{} · {} · {}", p.id, p.name, versions.join(", "));
                        out.line(&row, &row);
                    }
                }
            }
            Err(e) => out.line(
                format!("无法读取官方插件目录：{e}"),
                format!("Official catalogue unavailable: {e}"),
            ),
        },
        View::Gaming => {
            let lossless = cache::lossless_scaling();
            out.line(
                format!("Lossless Scaling：Steam 记录 {}、已安装 {}、找到 Lossless.dll {}。这些是本机记录，不核验许可。", lossless.registered, lossless.fully_installed, lossless.dll_present),
                format!("Lossless Scaling: {} Steam records, {} installed, {} with Lossless.dll. Local evidence only; Steam ownership is not verified.", lossless.registered, lossless.fully_installed, lossless.dll_present),
            );

            out.line("LSFG-VK：另选 Flatpak Steam 图形扩展。需要用户已安装 Lossless Scaling 并自行配置；此入口不是 Decky 插件。", "LSFG-VK: separate Flatpak Steam graphics extension. Requires your own installed Lossless Scaling and profile configuration; not a Decky plugin.");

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
                "Hosts 操作只导出备份和建议，不改系统文件或 DNS。",
                "Hosts tools export a backup and proposal. System files and DNS are not changed.",
            );
        }
        View::Clover => {
            out.line("Clover 引导设置", "Clover boot settings");
            #[cfg(feature = "gui")]
            out.clover_vendor_mounts.extend(
                clover::vendor_install_mounts()
                    .into_iter()
                    .map(slint::SharedString::from),
            );
            match clover::inspect() {
                Ok(items) if !items.is_empty() => for item in items {
                    let (zh, en) = if item.settings_writable {
                        #[cfg(feature = "gui")]
                        out.clover_mounts.push(item.mount.into());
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
            out.line("可导出超时、默认卷和主题草稿。仅在可写的 EFI 上可预览应用和撤销；未确认不改动。", "Export a timeout, default volume and theme draft. Preview apply and rollback only on writable EFI. Nothing changes without confirmation.");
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
            let (zh, en) = match dualboot::inspect() {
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
                    "可用证据不足，Windows 专用操作已隐藏",
                    "Windows evidence unavailable; Windows-specific controls are hidden",
                ),
            };
            out.line(zh, en);
            if let Ok(devices) = zram_runtime::report_devices() {
                for (name, used) in devices {
                    match used {
                        Some(kib) => out.line(
                            format!("{name} · 已用 {kib} KiB"),
                            format!("{name} · {kib} KiB used"),
                        ),
                        None => out.line(
                            format!("{name} · 未用于交换"),
                            format!("{name} · not active as swap"),
                        ),
                    }
                }
            }

            let status = advanced::inspect();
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
            match ntfs::discover() {
                Ok(volumes) if volumes.is_empty() => out.line(
                    "未找到可识别的 NTFS 分区。",
                    "No identifiable NTFS partitions found.",
                ),
                Ok(volumes) => {
                    for v in volumes {
                        let state = if v.mounted() {
                            ("已挂载，不生成草稿", "Mounted; drafting disabled")
                        } else {
                            ("未挂载", "Not mounted")
                        };
                        out.line(
                            format!("NTFS · {} · {} · {}", v.name(), v.uuid(), state.0),
                            format!("NTFS · {} · {} · {}", v.name(), v.uuid(), state.1),
                        );
                        if let Some(partition) = v.partuuid().and_then(|part| {
                            steamdeck_toolbox::ntfs::gpt_capture_selector(part, v.uuid())
                        }) {
                            out.line(
                                format!("引导扇区备份选择：{partition}"),
                                format!("Boot-sector capture selector: {partition}"),
                            );
                        }
                    }
                }
                Err(_) => out.line(
                    "无法读取 NTFS 分区列表（需要可用的 lsblk）。",
                    "NTFS list unavailable (requires working lsblk).",
                ),
            }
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
            for (zh, en, v) in [
                ("UEFI 启动", "UEFI boot", status.uefi),
                (
                    "可见 EFI 变量",
                    "Visible EFI variables",
                    status.efi_variables,
                ),
                ("ZRAM 设备", "ZRAM device", status.zram),
            ] {
                let (vzh, ven) = state(v);
                out.line(format!("{zh}：{vzh}"), format!("{en}: {ven}"));
            }
            for (zh, en, count) in [
                ("活动 Swap 文件", "Active swap files", status.swap_files),
                (
                    "活动 Swap 分区（含 ZRAM）",
                    "Active swap partitions (including ZRAM)",
                    status.swap_partitions,
                ),
                (
                    "已挂载 NTFS",
                    "Mounted NTFS filesystems",
                    status.mounted_ntfs,
                ),
                (
                    "fstab 中的 NTFS 条目",
                    "NTFS entries in fstab",
                    status.configured_ntfs,
                ),
            ] {
                out.field(zh, en, count.map(|n| n.to_string()));
            }
            out.line(
                "\n此报告只读。只有明确选择并授权持久 NTFS 操作才会更改 fstab。",
                "\nThis report is read-only. Only explicitly authorized persistent NTFS operations change fstab.",
            );
        }
        View::Manage => {
            if platform_tools {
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

#[cfg(feature = "gui")]
slint::include_modules!();

#[cfg(feature = "gui")]
fn set_catalog(app: &Toolbox, system: flatpak::Status, user: flatpak::Status) {
    fn model(
        status: flatpak::Status,
    ) -> (slint::ModelRc<CatalogRow>, slint::ModelRc<CatalogRow>, bool) {
        let known = matches!(status, flatpak::Status::Available(_));
        let installed = match status {
            flatpak::Status::Available(apps) => apps,
            _ => Vec::new(),
        };
        let rows = catalog::APPS
            .iter()
            .map(|&(zh, en, id)| CatalogRow {
                id: id.into(),
                name_zh: zh.into(),
                name_en: en.into(),
                installed: installed.iter().any(|app| catalog::matches_id(id, &app.id)),
            })
            .collect::<Vec<_>>();
        let actual = installed
            .into_iter()
            .filter(|app| flatpak::valid_app(&app.id))
            .map(|app| {
                let name = if app.name.is_empty() {
                    app.id.clone()
                } else {
                    app.name
                };
                CatalogRow {
                    id: app.id.into(),
                    name_zh: name.clone().into(),
                    name_en: name.into(),
                    installed: true,
                }
            })
            .collect::<Vec<_>>();
        (
            std::rc::Rc::new(slint::VecModel::from(rows)).into(),
            std::rc::Rc::new(slint::VecModel::from(actual)).into(),
            known,
        )
    }

    let (rows, installed, known) = model(system);
    app.set_installed_system_rows(installed);
    app.set_catalog_system_rows(rows);
    app.set_catalog_system_known(known);
    let (rows, installed, known) = model(user);
    app.set_installed_user_rows(installed);
    app.set_catalog_user_rows(rows);
    app.set_catalog_user_known(known);
}

#[cfg(feature = "gui")]
fn catalog_state(view: View) -> Option<(flatpak::Status, flatpak::Status)> {
    if !matches!(view, View::Manage) {
        return None;
    }
    let task = std::thread::spawn(|| flatpak::installed_for(Some(flatpak::Scope::System)));
    let user = flatpak::installed_for(Some(flatpak::Scope::User));
    Some((task.join().unwrap_or(flatpak::Status::Failed), user))
}

#[cfg(feature = "gui")]
fn clover_target_available(
    page: i32,
    mounts: &slint::ModelRc<slint::SharedString>,
    target: &str,
) -> bool {
    page == 7
        && target.starts_with('/')
        && target
            .split_once('|')
            .is_some_and(|(mount, _)| slint::Model::iter(mounts).any(|path| path.as_str() == mount))
}

#[cfg(feature = "gui")]
fn apply_theme(app: &Toolbox, theme: steamdeck_toolbox::preferences::Theme) {
    let style = theme.style();
    let color =
        |rgb: u32| slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    app.set_theme_colors(ThemeColors {
        background: color(style.background),
        title: color(style.title),
        muted: color(style.muted),
        accent: color(style.accent),
        dark_controls: style.dark_controls,
        large_type: style.large_type,
    });
}

#[cfg(feature = "gui")]
fn gui(clover_only: bool) -> Result<(), slint::PlatformError> {
    use slint::ComponentHandle;
    let app = Toolbox::new()?;
    app.set_clover_only(clover_only);
    let platform_tools = system::BuildArchitecture::current().allows_platform_tools();
    app.set_limited_architecture(!platform_tools);
    app.set_decky_service_supported(
        platform_tools
            && system::inspect().host_os == system::HostOs::SteamOs
            && unsafe { libc::geteuid() } != 0,
    );
    app.set_calibrate_sticks(device_tools::Calibration::Thumbsticks.available());
    app.set_calibrate_triggers(device_tools::Calibration::Triggers.available());
    let prefs = steamdeck_toolbox::preferences::read();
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
    app.on_catalog_match(|label, id, query| {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || label.to_lowercase().contains(&query)
            || id.to_lowercase().contains(&query)
            || catalog::candidates(&id)
                .iter()
                .any(|alias| alias.to_lowercase().contains(&query))
    });
    use steamdeck_toolbox::preferences::{self, Language, Preferences, Theme};
    let labels = |english: bool| {
        slint::ModelRc::new(slint::VecModel::from(
            Theme::all()
                .map(|theme| {
                    let style = theme.style();
                    slint::SharedString::from(if english {
                        style.label_en
                    } else {
                        style.label_zh
                    })
                })
                .collect::<Vec<_>>(),
        ))
    };
    app.set_themes_en(labels(true));
    app.set_themes_zh(labels(false));
    app.set_english(prefs.language.english());
    app.set_language_index(prefs.language.index());
    app.set_theme_index(prefs.theme.index());
    apply_theme(&app, prefs.theme);
    let weak_theme = app.as_weak();
    app.on_save_preferences(move |language, index| {
        let (Some(app), Some(language), Some(theme)) = (
            weak_theme.upgrade(),
            Language::from_index(language),
            Theme::from_index(index),
        ) else {
            return;
        };
        apply_theme(&app, theme);
        app.set_english(language.english());
        if let Err(e) = preferences::write(Preferences { language, theme }) {
            eprintln!("Could not save preferences: {e}");
        }
    });
    let weak = app.as_weak();
    app.on_load(move |index| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if app.get_busy() {
            return;
        }
        if app.get_page() != index {
            app.set_notice_zh("".into());
            app.set_notice_en("".into());
        }
        app.set_page(index);
        app.set_busy(true);
        app.set_summary_zh("正在读取……".into());
        app.set_summary_en("Reading…".into());
        let weak = weak.clone();
        std::thread::spawn(move || {
            let dual = index == 4 && dualboot::inspect().detected();
            let data = report(View::from_index(index));
            let catalog = catalog_state(View::from_index(index));
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_windows_detected(dual);
                if let Some((system, user)) = catalog {
                    set_catalog(&app, system, user);
                }
                app.set_clover_mounts(
                    std::rc::Rc::new(slint::VecModel::from(data.clover_mounts)).into(),
                );
                app.set_clover_vendor_mounts(
                    std::rc::Rc::new(slint::VecModel::from(data.clover_vendor_mounts)).into(),
                );
                app.set_asklink_state(data.asklink_state.into());
                app.set_summary_zh(data.zh.into());
                app.set_summary_en(data.en.into());
                app.set_busy(false);
            });
        });
    });
    let search_epoch = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let weak = app.as_weak();
    let epoch_for_search = search_epoch.clone();
    app.on_online_search(move |system, query| {
        let Some(app) = weak.upgrade() else { return };
        let ticket = epoch_for_search.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let epoch = epoch_for_search.clone();
        app.set_online_query(query.clone());
        app.set_online_system(system);
        app.set_online_state(1);
        app.set_online_rows(Default::default());
        let weak = weak.clone();
        std::thread::spawn(move || {
            let scope = if system {
                flatpak::Scope::System
            } else {
                flatpak::Scope::User
            };
            let result = flatpak::search_online(scope, &query);
            let _ = weak.upgrade_in_event_loop(move |app| {
                if epoch.load(std::sync::atomic::Ordering::Relaxed) != ticket {
                    return;
                }
                match result {
                    Ok(rows) => {
                        let empty = rows.is_empty();
                        let rows = rows
                            .into_iter()
                            .map(|row| CatalogRow {
                                id: row.id.into(),
                                name_en: row.name.clone().into(),
                                name_zh: row.name.into(),
                                installed: row.installed,
                            })
                            .collect::<Vec<_>>();
                        app.set_online_rows(std::rc::Rc::new(slint::VecModel::from(rows)).into());
                        app.set_online_state(if empty { 3 } else { 2 });
                    }
                    Err(_) => app.set_online_state(4),
                }
            });
        });
    });
    let pending = std::rc::Rc::new(std::cell::RefCell::new(None::<Action>));
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let weak = app.as_weak();
    let request = pending.clone();
    app.on_preview(move |index, system, target| {
        let Some(app) = weak.upgrade() else { return };
        if app.get_busy() || app.get_confirming() {
            return;
        }
        if matches!(index, 72 | 73)
            && !clover_target_available(app.get_page(), &app.get_clover_mounts(), &target)
        {
            return;
        }
        if matches!(index, 98 | 99)
            && (system
                || !clover_target_available(
                    app.get_page(),
                    &app.get_clover_vendor_mounts(),
                    &target,
                ))
        {
            return;
        }
        let op = match index {
            0 => "flathub",
            1 => "install",
            2 => "uninstall",
            3 => "update",
            4 => "ge-install",
            5 => "ge-remove",
            6 => "shader-backup",
            7 => "shader-restore",
            8 => "game-install",
            9 => "game-launch",
            10 => "game-guide",
            11 => "zram-export",
            12 => "ntfs-draft",
            13 => "ntfs-rollback",
            14 => "clover-backup",
            15 => "clover-rehearse",
            16 => "flathub-mirror",
            17 => "decky-plugin-install",
            18 => "decky-plugin-update",
            19 => "decky-plugin-remove",
            20 => "decky-plugin-restore",
            21 => "decky-store-install",
            22 => "decky-store-update",
            23 => "decky-service-install",
            24 => "decky-service-remove",
            25 => "decky-service-start",
            26 => "decky-service-stop",
            27 => "ubisoft-install",
            28 => "ubisoft-launch",
            29 => "ubisoft-remove",
            30 => "ubisoft-restore",
            31 => "epic-install",
            32 => "epic-launch",
            33 => "epic-remove",
            34 => "epic-restore",
            35 => "battlenet-install",
            36 => "battlenet-launch",
            37 => "battlenet-remove",
            38 => "battlenet-restore",
            39 => "shader-purge",
            40 => "compat-backup",
            41 => "compat-restore",
            42 => "compat-purge",
            43 => "catalog-install",
            44 => "online-install",
            45 => "flatpak-shortcut",
            46 => "clover-settings-draft",
            47 => "ntfs-mount-ro",
            48 => "ntfs-unmount",
            49 => "ntfs-check",
            50 => "ntfs-register-ro",
            51 => "ntfs-unregister",
            52 => "zram-pause",
            53 => "zram-resume",
            54 => "deck-calibrate-sticks",
            55 => "deck-calibrate-triggers",
            56 => "hosts-steam-draft",
            57 => "cachy-install",
            58 => "cachy-remove",
            59 => "dw-install",
            60 => "dw-remove",
            61 => "ge-install-flatpak",
            62 => "ge-remove-flatpak",
            63 => "cachy-install-flatpak",
            64 => "cachy-remove-flatpak",
            65 => "dw-install-flatpak",
            66 => "dw-remove-flatpak",
            67 => "lsfg-flatpak-install",
            68 => "lsfg-flatpak-remove",
            69 => "lsfg-native-install",
            70 => "lsfg-native-remove",
            71 => "lsfg-native-restore",
            72 => "clover-settings-apply",
            73 => "clover-settings-rollback",
            74 => "watt-install",
            75 => "watt-launch",
            76 => "watt-remove",
            77 => "watt-restore",
            78 => "ntfs-flags",
            79 => "clover-esp-backup",
            80 => "clover-esp-rehearse",
            81 => "clover-esp-verify",
            82 => "clover-release-stage",
            83 => "clover-release-verify",
            84 => "clover-release-rehearse",
            85 => "decky-vendor-install",
            86 => "decky-vendor-update",
            87 => "ntfs-hibernation",
            88 => "krdc-install",
            89 => "krdc-launch",
            90 => "krdc-remove",
            91 => "clover-settings-shortcut",
            92 => "toolbox-desktop-shortcut",
            93 => "vendor-guide",
            94 => "decky-service-update",
            95 => "decky-service-rollback-update",
            96 => "clover-upstream-candidate",
            97 => "clover-upstream-migrate",
            98 => "clover-vendor-install-new",
            99 => "clover-vendor-install-park",
            100 => "proton-external-park",
            101 => "proton-external-restore",
            102 => "proton-external-park-flatpak",
            103 => "proton-external-restore-flatpak",
            104 => "ntfs-boot-capture",
            105 => "ubisoft-export-installer",
            106 => "epic-export-installer",
            107 => "battlenet-export-installer",
            108 => "anydesk-legacy-park",
            109 => "anydesk-legacy-restore",
            110 => "asklink-stage",
            111 => "asklink-verify",
            112 => "asklink-park",
            113 => "asklink-restore",
            114 => "clover-upstream-migrate-display",
            115 => "decky-user-park",
            116 => "decky-user-restore",
            117 => "decky-service-install-stopped",
            118 => "decky-service-activate",
            119 => "anydesk-install",
            120 => "anydesk-update",
            121 => "anydesk-launch",
            122 => "anydesk-remove",
            123 => "krdc-update",
            124 => "asklink-install",
            125 => "asklink-launch",
            126 => "asklink-remove",
            127 => "asklink-purge",
            128 => "ntfs-windows-recovery",

            _ => return,
        };
        let scope = if system {
            flatpak::Scope::System
        } else {
            flatpak::Scope::User
        };
        match Action::parse(op, scope, target.as_str()) {
            Ok(action) if !action.allowed_on(system::BuildArchitecture::current()) => {
                app.set_notice_zh("此构建架构暂不支持该操作，未作改动。".into());
                app.set_notice_en(
                    "This action is unavailable on this build architecture. No changes made."
                        .into(),
                );
                app.set_confirming(false);
                request.borrow_mut().take();
            }
            Ok(action) => {
                app.set_notice_zh(action.plan(false).into());
                app.set_notice_en(action.plan(true).into());
                app.set_confirming(true);
                *request.borrow_mut() = Some(action);
            }
            Err(e) => {
                app.set_notice_zh(format!("操作或目标无效：{e}").into());
                app.set_notice_en(e.into());
                app.set_confirming(false);
            }
        }
    });
    let weak = app.as_weak();
    let request = pending.clone();
    app.on_reject(move || {
        request.borrow_mut().take();
        if let Some(app) = weak.upgrade() {
            app.set_confirming(false);
            app.set_notice_zh("已取消，未改动。".into());
            app.set_notice_en("Cancelled. No changes made.".into());
        }
    });
    let flag = cancel.clone();
    app.on_cancel_operation(move || flag.store(true, std::sync::atomic::Ordering::Relaxed));
    let weak = app.as_weak();
    app.on_confirm(move || {
        let (Some(action), Some(app)) = (pending.borrow_mut().take(), weak.upgrade()) else {
            return;
        };
        if app.get_busy() {
            return;
        }
        app.set_confirming(false);
        search_epoch.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        app.set_online_state(0);
        app.set_busy(true);
        app.set_operation_running(true);
        app.set_cancellable(action.can_cancel());
        app.set_notice_zh("正在执行，请勿关闭工具箱。".into());
        app.set_notice_en("Working. Keep the Toolbox open.".into());
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        let (weak, cancel) = (weak.clone(), cancel.clone());
        let view = View::from_index(app.get_page());
        std::thread::spawn(move || {
            let drafted = matches!(&action, Action::Clover(clover::Request::Settings(_)));
            let result = action.execute(&cancel);
            let catalog = catalog_state(view);
            let data = report(view);
            let _ = weak.upgrade_in_event_loop(move |app| {
                if let Some((system, user)) = catalog {
                    set_catalog(&app, system, user);
                }
                if drafted
                    && let Ok(Some(ref path)) = result
                    && let Some(name) = std::path::Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                {
                    app.set_clover_draft_id(name.into());
                }
                let (zh, en) = match result {
                    Ok(Some(detail)) => (format!("完成：{detail}"), format!("Done: {detail}")),
                    Ok(None) => ("完成。".into(), "Done.".into()),
                    Err(detail) => (
                        format!("未完成：{detail}"),
                        format!("Not completed: {detail}"),
                    ),
                };
                app.set_notice_zh(zh.into());
                app.set_notice_en(en.into());
                app.set_clover_mounts(
                    std::rc::Rc::new(slint::VecModel::from(data.clover_mounts)).into(),
                );
                app.set_clover_vendor_mounts(
                    std::rc::Rc::new(slint::VecModel::from(data.clover_vendor_mounts)).into(),
                );
                app.set_asklink_state(data.asklink_state.into());
                app.set_summary_zh(data.zh.into());
                app.set_summary_en(data.en.into());
                app.set_cancellable(false);
                app.set_operation_running(false);
                app.set_busy(false);
            });
        });
    });
    let weak = app.as_weak();
    app.window().on_close_requested(move || {
        if weak
            .upgrade()
            .is_some_and(|app| app.get_operation_running())
        {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
    app.invoke_load(if clover_only { 7 } else { 0 });
    if !clover_only && platform_tools {
        let weak = app.as_weak();
        std::thread::spawn(move || {
            use steamdeck_toolbox::startup_cache::{
                OnlineResult, ResultState, check, check_online,
            };
            let (zh, en) = match check_online() {
                Ok(OnlineResult::Current) => (
                    "在线更新：已核验渠道与当前版本一致。".into(),
                    "Online updates: verified feed matches the active release.".into(),
                ),
                Ok(OnlineResult::Available(version)) => (
                    format!("在线更新：发现已验签的新版 {version}；未下载安装。"),
                    format!(
                        "Online update {version} has signed metadata. Not downloaded or installed."
                    ),
                ),
                Err(e) => {
                    eprintln!("HTTPS startup update check refused: {e}");
                    (
                        "在线更新检查未完成；可运行 --check-startup-https 查看原因。".into(),
                        "Online update check not completed. Run --check-startup-https for details."
                            .into(),
                    )
                }
                Ok(OnlineResult::Disabled) => match check() {
                    Ok(ResultState::Disabled) => return,
                    Ok(ResultState::UpToDateInCache) => (
                        "离线更新：缓存中没有新版。".into(),
                        "Offline updates: no newer version in this cache.".into(),
                    ),
                    Ok(ResultState::Available(version)) => (
                        format!("离线更新：当前选定版有已核验升级 {version}，未安装。"),
                        format!(
                            "Offline update {version} verified for the selected release. Not installed."
                        ),
                    ),
                    Err(e) => {
                        eprintln!("Startup update check refused: {e}");
                        (
                        "离线更新检查未完成；可运行 --check-startup-cache 查看原因。".into(),
                        "Offline update check not completed. Run --check-startup-cache for details.".into(),
                    )
                    }
                },
            };
            let _ = weak.upgrade_in_event_loop(move |app| {
                app.set_startup_update_zh(zh.into());
                app.set_startup_update_en(en.into());
            });
        });
    }
    app.run()
}

fn action_cli(args: &[String]) -> ExitCode {
    let Some(op) = args.first() else {
        eprintln!("Missing operation.");
        return ExitCode::from(2);
    };
    let mut scope = flatpak::Scope::User;
    let mut seen_scope = false;
    let mut apply = false;
    let mut target = None;
    for arg in &args[1..] {
        match arg.as_str() {
            "--apply" if !apply => apply = true,
            "--system" | "--user" if !seen_scope => {
                seen_scope = true;
                if arg == "--system" {
                    scope = flatpak::Scope::System;
                }
            }
            s if !s.starts_with('-') && target.is_none() => target = Some(s),
            _ => {
                eprintln!("Invalid argument: {arg}");
                return ExitCode::from(2);
            }
        }
    }
    match Action::parse(op, scope, target.unwrap_or("")) {
        Ok(action) if !action.allowed_on(system::BuildArchitecture::current()) => {
            eprintln!("This action is not available on this build architecture; no changes made.");
            ExitCode::FAILURE
        }
        Ok(action) if !apply => {
            println!(
                "Plan: {}\nNo changes made. Add --apply to confirm.",
                action.plan(true)
            );
            ExitCode::SUCCESS
        }
        Ok(action) => match action.execute(&AtomicBool::new(false)) {
            Ok(detail) => {
                println!("Done. {}", detail.unwrap_or_default());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str);
    if !system::BuildArchitecture::current().allows_platform_tools()
        && matches!(
            command,
            Some(
                "--check-startup-cache"
                    | "--check-startup-https"
                    | "--managed-release"
                    | "--check-cached-update"
                    | "--upgrade-release"
                    | "--select-release"
                    | "--stage-release"
                    | "--prepare-release-manifest"
                    | "--verify-release"
                    | "--stage-release-feed"
                    | "--install-release-feed"
                    | "--decky-state-restore"
                    | "--decky-state-park"
                    | "--decky-state-reapply"
                    | "--decky-state-backup"
                    | "--decky-state-rehearse"
                    | "--clover-order-plan"
                    | "--clover-settings"
                    | "--check-watt-legacy-trust"
                    | "--legacy-desktop"
            )
        )
    {
        eprintln!("This command is not available on this build architecture; no changes made.");
        return ExitCode::FAILURE;
    }
    match command {
        Some("--help" | "-h") => println!(
            "SteamOS Toolbox\n\nRun without arguments for the desktop app.\nProton actions accept a -flatpak suffix to select Flatpak Steam.\n--import-legacy-preferences [--apply]\n--prepare-release-manifest ARCHIVE\n--install-release-feed PRIVATE_FEED --public-key HEX --to NEW_ABSOLUTE_DIR [--apply]\n--stage-release-feed ARCHIVE MANIFEST SIGNATURE --public-key HEX --to NEW_ABSOLUTE_DIR [--apply]\n--verify-release ARCHIVE MANIFEST SIGNATURE --public-key HEX\n--stage-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to NEW_ABSOLUTE_DIR\n--check-watt-legacy-trust DER_SHA256\n--legacy-desktop park|restore [--apply]\n--check-startup-cache\n--check-startup-https\n--managed-release init|upgrade ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR [--apply]\n--managed-release status|rollback --public-key HEX --to PRIVATE_DIR [--apply only for rollback]\n--managed-release launch --public-key HEX --to PRIVATE_DIR [--version]\n--managed-release shortcut --public-key HEX --to PRIVATE_DIR [--apply]\n--managed-release fetch HTTPS_DIRECTORY --public-key HEX --to PRIVATE_DIR [--apply]\n--check-cached-update CACHE --public-key HEX --to PRIVATE_DIR --current ARCHIVE MANIFEST SIGNATURE\n--upgrade-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR --replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE [--apply]\n--select-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR [--replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE]\n--decky-state-backup [--apply]\n--decky-state-rehearse decky-state-ID [--apply]\n--decky-state-restore|--decky-state-park|--decky-state-reapply decky-state-ID settings|data [--apply]\n--clover-settings opens the standalone settings window.\n--clover-order-plan MOUNT previews a verified existing Clover entry first, read only.\n--search-flathub QUERY [--user|--system]\n--inspect system|flatpak|caches|manage|advanced|gaming|decky-store|decky-services|decky-retirement|decky-user-retirement|watt-legacy-anchor|clover|device [--en]\n--action flathub|flathub-mirror|install|catalog-install|online-install|flatpak-shortcut|uninstall|update|ge-install|ge-remove|proton-offline|proton-external-park|proton-external-restore|cachy-install|cachy-remove|dw-install|dw-remove|shader-backup|shader-restore|shader-purge|compat-backup|compat-restore|compat-purge|game-install|game-launch|game-guide|vendor-guide|zram-export|zram-pause|zram-resume|deck-calibrate-sticks|deck-calibrate-triggers|hosts-steam-draft|ntfs-image-boot-rehearse|ntfs-image-backup-boot-rehearse|ntfs-image-zeroed-primary-rehearse|ntfs-image-zeroed-backup-rehearse|ntfs-draft|ntfs-rollback|ntfs-mount-ro|ntfs-unmount|ntfs-check|ntfs-flags|ntfs-hibernation|ntfs-windows-recovery|ntfs-boot-capture|ntfs-register-ro|ntfs-unregister|clover-backup|clover-rehearse|clover-esp-backup|clover-esp-rehearse|clover-esp-verify|esp-image-capture|esp-image-import|esp-image-verify|esp-image-rehearse|clover-upstream-stage|clover-upstream-candidate|clover-upstream-migrate|clover-upstream-migrate-display|clover-release-stage|clover-release-verify|clover-release-rehearse|clover-restore-missing|clover-restore-park|clover-install-new|clover-vendor-install-new|clover-vendor-install-park|clover-install-rollback|clover-primary-reinstall|clover-primary-rollback|clover-tree-replace|clover-tree-rollback|clover-tree-recover|clover-loader-update|clover-loader-rollback|clover-settings-draft|clover-settings-apply|clover-settings-rollback|clover-settings-shortcut|toolbox-desktop-shortcut|decky-plugin-install|decky-plugin-update|decky-plugin-remove|decky-plugin-restore|decky-vendor-install|decky-vendor-update|decky-store-install|decky-store-update|decky-user-park|decky-user-restore|decky-service-install|decky-service-install-stopped|decky-service-update|decky-service-rollback-update|decky-service-activate|decky-service-remove|decky-service-start|decky-service-stop|lsfg-flatpak-install|lsfg-flatpak-remove|lsfg-native-install|lsfg-native-remove|lsfg-native-restore|ubisoft-export-installer|epic-export-installer|battlenet-export-installer|ubisoft-install|ubisoft-launch|ubisoft-remove|ubisoft-restore|epic-install|epic-launch|epic-remove|epic-restore|battlenet-install|battlenet-launch|battlenet-remove|battlenet-restore|asklink-stage|asklink-verify|asklink-park|asklink-restore|anydesk-install|anydesk-update|anydesk-launch|anydesk-remove|krdc-update|asklink-install|asklink-launch|asklink-remove|asklink-purge|anydesk-legacy-park|anydesk-legacy-restore|krdc-install|krdc-launch|krdc-remove|watt-install|watt-launch|watt-remove|watt-restore [target] [--user|--system] [--apply]"
        ),
        Some("--version" | "-V") => println!("SteamOS Toolbox {}", env!("CARGO_PKG_VERSION")),
        Some("--search-flathub") if (2..=3).contains(&args.len()) => {
            let scope = match args.get(2).map(String::as_str) {
                None | Some("--user") => flatpak::Scope::User,
                Some("--system") => flatpak::Scope::System,
                _ => return ExitCode::from(2),
            };
            match flatpak::search_online(scope, &args[1]) {
                Ok(rows) => {
                    for row in rows {
                        println!(
                            "{}\t{}{}",
                            row.id,
                            row.name,
                            if row.installed { " [installed]" } else { "" }
                        );
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-watt-legacy-trust") if args.len() == 2 => {
            match steamdeck_toolbox::watt_legacy_anchor::check_system_tls_bundle(&args[1]) {
                Ok((total, matches)) => println!(
                    "Generated SteamOS TLS bundle: {matches} matching certificate(s) among {total}. Other trust stores and applications were not checked. Nothing was changed."
                ),
                Err(e) => {
                    eprintln!("Generated SteamOS TLS bundle result unknown: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--legacy-desktop")
            if matches!(args.len(), 2 | 3) && (args.len() == 2 || args[2] == "--apply") =>
        {
            let restore = match args[1].as_str() {
                "park" => false,
                "restore" => true,
                _ => return ExitCode::from(2),
            };
            match steamdeck_toolbox::shortcuts::legacy_desktop(restore, args.len() == 3) {
                Ok(message) => println!("{message}"),
                Err(e) => {
                    eprintln!("Legacy Desktop action refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-startup-cache") if args.len() == 1 => {
            use steamdeck_toolbox::startup_cache::{ResultState, check};
            match check() {
                Ok(ResultState::Disabled) => println!("Startup cache check is disabled."),
                Ok(ResultState::UpToDateInCache) => {
                    println!("No newer compatible startup cache package. Nothing was installed.")
                }
                Ok(ResultState::Available(version)) => {
                    println!("Verified startup cache update {version}. Nothing was installed.")
                }
                Err(e) => {
                    eprintln!("Startup cache check refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-startup-https") if args.len() == 1 => {
            use steamdeck_toolbox::startup_cache::{OnlineResult, check_online};
            match check_online() {
                Ok(OnlineResult::Disabled) => println!("HTTPS startup update check is disabled."),
                Ok(OnlineResult::Current) => {
                    println!("Verified HTTPS feed matches the active release.")
                }
                Ok(OnlineResult::Available(version)) => {
                    println!(
                        "Verified HTTPS update metadata {version}. No archive downloaded or installed."
                    )
                }
                Err(e) => {
                    eprintln!("HTTPS startup update check refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--managed-release") => {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, managed};
            let result = match args.get(1).map(String::as_str) {
                Some("init" | "upgrade")
                    if matches!(args.len(), 9 | 10)
                        && args[5] == "--public-key"
                        && args[7] == "--to"
                        && (args.len() == 9 || args[9] == "--apply") =>
                {
                    let apply = args.len() == 10;
                    managed::install(
                        Path::new(&args[8]),
                        SignedRelease {
                            archive: Path::new(&args[2]),
                            manifest: Path::new(&args[3]),
                            signature: Path::new(&args[4]),
                        },
                        &args[6],
                        args[1] == "init",
                        apply,
                    )
                    .map(|release| {
                        format!(
                            "{} managed release {}. Not launched.",
                            if apply {
                                "Activated"
                            } else {
                                "Verified (not activated)"
                            },
                            release.version
                        )
                    })
                }
                Some("fetch")
                    if matches!(args.len(), 7 | 8)
                        && args[3] == "--public-key"
                        && args[5] == "--to"
                        && (args.len() == 7 || args[7] == "--apply") =>
                {
                    use steamdeck_toolbox::release_verify::network::{Update, fetch};
                    fetch(&args[2], &args[4], Path::new(&args[6]), args.len() == 8).map(|update| {
                        match update {
                            Update::Current => "No newer version in this signed feed.".into(),
                            Update::Preview(version) => format!(
                                "Signed feed advertises {version}. Archive not downloaded; nothing changed."
                            ),
                            Update::Activated(version) => format!(
                                "Downloaded and activated verified release {version}. Not started."
                            ),
                        }
                    })
                }
                Some("launch" | "shortcut")
                    if matches!(args.len(), 6 | 7)
                        && args[2] == "--public-key"
                        && args[4] == "--to"
                        && (args.len() == 6
                            || (args[1] == "launch" && args[6] == "--version")
                            || (args[1] == "shortcut" && args[6] == "--apply")) =>
                {
                    let store = Path::new(&args[5]);
                    let key = &args[3];
                    if args[1] == "launch" {
                        managed::launch(store, key, args.len() == 7).map(|()| String::new())
                    } else {
                        let apply = args.len() == 7;
                        steamdeck_toolbox::shortcuts::managed_shortcut(store, key, apply).map(
                            |path| {
                                format!(
                                    "{} managed shortcut: {}.",
                                    if apply {
                                        "Created"
                                    } else {
                                        "Preview (no writes)"
                                    },
                                    path.display()
                                )
                            },
                        )
                    }
                }
                Some("status" | "rollback")
                    if matches!(args.len(), 6 | 7)
                        && args[2] == "--public-key"
                        && args[4] == "--to"
                        && (args.len() == 6 || (args[1] == "rollback" && args[6] == "--apply")) =>
                {
                    let dir = Path::new(&args[5]);
                    let key = &args[3];
                    if args[1] == "status" {
                        managed::status(dir, key).map(|s| {
                            format!(
                                "Active managed release {}. Previous: {}.",
                                s.active.version,
                                s.previous
                                    .map(|p| p.version)
                                    .unwrap_or_else(|| "none".into())
                            )
                        })
                    } else {
                        managed::rollback(dir, key, args.len() == 7).map(|r| {
                            format!(
                                "{} managed release {}. Not launched.",
                                if args.len() == 7 {
                                    "Restored"
                                } else {
                                    "Verified rollback to"
                                },
                                r.version
                            )
                        })
                    }
                }
                _ => return ExitCode::from(2),
            };
            match result {
                Ok(message) => println!("{message}"),
                Err(error) => {
                    eprintln!("Managed release action failed: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--install-release-feed")
            if matches!(args.len(), 6 | 7)
                && args[2] == "--public-key"
                && args[4] == "--to"
                && (args.len() == 6 || args[6] == "--apply") =>
        {
            use std::path::Path;
            let apply = args.len() == 7;
            match steamdeck_toolbox::release_verify::feed::install(
                Path::new(&args[1]),
                &args[3],
                Path::new(&args[5]),
                apply,
            ) {
                Ok(result) => println!(
                    "{} {} in {}. Key SHA-256: {}. No program started.",
                    if apply {
                        "Installed private Toolbox release"
                    } else {
                        "Preview only (no installation). Verified complete Toolbox release"
                    },
                    result.version,
                    args[5],
                    result.key_sha256
                ),
                Err(error) => {
                    eprintln!("Offline installation refused: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--stage-release-feed")
            if matches!(args.len(), 8 | 9)
                && args[4] == "--public-key"
                && args[6] == "--to"
                && (args.len() == 8 || args[8] == "--apply") =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, feed};
            let release = SignedRelease {
                archive: Path::new(&args[1]),
                manifest: Path::new(&args[2]),
                signature: Path::new(&args[3]),
            };
            let apply = args.len() == 9;
            match feed::stage(release, &args[5], Path::new(&args[7]), apply) {
                Ok(result) if apply => println!(
                    "Staged private release feed {}. Key SHA-256: {}. Nothing was uploaded.",
                    result.version, result.key_sha256
                ),
                Ok(result) => println!(
                    "Verified release feed {}. Key SHA-256: {}. No directory published; add --apply to stage a local copy.",
                    result.version, result.key_sha256
                ),
                Err(error) => {
                    eprintln!("Release feed refused: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--check-cached-update")
            if args.len() == 10
                && args[2] == "--public-key"
                && args[4] == "--to"
                && args[6] == "--current" =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, check_cached_update};
            let current = SignedRelease {
                archive: Path::new(&args[7]),
                manifest: Path::new(&args[8]),
                signature: Path::new(&args[9]),
            };
            match check_cached_update(Path::new(&args[1]), current, &args[3], Path::new(&args[5])) {
                Ok(Some(v)) => println!(
                    "Verified cached update {}. Nothing was installed.",
                    v.version
                ),
                Ok(None) => {
                    println!("No newer compatible package in this cache. Nothing was installed.")
                }
                Err(e) => {
                    eprintln!("Cached update check refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--upgrade-release")
            if matches!(args.len(), 12 | 13)
                && args[4] == "--public-key"
                && args[6] == "--to"
                && args[8] == "--replace"
                && (args.len() == 12 || args[12] == "--apply") =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, upgrade};
            let input = |i: usize| SignedRelease {
                archive: Path::new(&args[i]),
                manifest: Path::new(&args[i + 1]),
                signature: Path::new(&args[i + 2]),
            };
            let apply = args.len() == 13;
            match upgrade(input(1), input(9), &args[5], Path::new(&args[7]), apply) {
                Ok(v) if apply => println!("Selected verified upgrade {}. Not started.", v.version),
                Ok(v) => println!(
                    "Verified upgrade {}. No changes to selected desktop. Add --apply to confirm.",
                    v.version
                ),
                Err(e) => {
                    eprintln!("Release upgrade refused: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--select-release")
            if matches!(args.len(), 8 | 12)
                && args[4] == "--public-key"
                && args[6] == "--to"
                && (args.len() == 8 || args[8] == "--replace") =>
        {
            use std::path::Path;
            use steamdeck_toolbox::release_verify::{SignedRelease, select};
            let input = |i: usize| SignedRelease {
                archive: Path::new(&args[i]),
                manifest: Path::new(&args[i + 1]),
                signature: Path::new(&args[i + 2]),
            };
            match select(
                input(1),
                (args.len() == 12).then(|| input(9)),
                &args[5],
                Path::new(&args[7]),
            ) {
                Ok(v) => println!(
                    "Selected verified SteamOS Toolbox {} in selected-steamos-toolbox. Not started.",
                    v.version
                ),
                Err(e) => {
                    eprintln!("Release selection failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--stage-release")
            if args.len() == 8 && args[4] == "--public-key" && args[6] == "--to" =>
        {
            use std::path::Path;
            match steamdeck_toolbox::release_verify::stage(
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                &args[5],
                Path::new(&args[7]),
            ) {
                Ok(v) => println!(
                    "Staged verified SteamOS Toolbox {} with supplied key SHA-256 {}. Not activated.",
                    v.version, v.key_sha256
                ),
                Err(e) => {
                    eprintln!("Release staging failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--import-legacy-preferences")
            if args.len() == 1 || args == ["--import-legacy-preferences", "--apply"] =>
        {
            let apply = args.len() == 2;
            match steamdeck_toolbox::preferences::import_legacy(apply) {
                Ok(pref) => {
                    println!(
                        "{}: language={}, appearance={}.",
                        if apply { "Imported" } else { "Preview only" },
                        pref.language.id(),
                        pref.theme.id()
                    );
                    if !apply {
                        println!("No changes made. Add --apply to confirm.");
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--prepare-release-manifest") if args.len() == 2 => {
            use std::io::Write;
            let result =
                steamdeck_toolbox::release_verify::prepare_manifest(std::path::Path::new(&args[1]))
                    .and_then(|bytes| std::io::stdout().lock().write_all(&bytes));
            if let Err(error) = result {
                eprintln!("Release manifest preparation failed: {error}");
                return ExitCode::FAILURE;
            }
        }
        Some("--verify-release") if args.len() == 6 && args[4] == "--public-key" => {
            use std::path::Path;
            match steamdeck_toolbox::release_verify::verify(
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                &args[5],
            ) {
                Ok(v) => println!(
                    "Verified SteamOS Toolbox {} with supplied key SHA-256 {}. Not installed.",
                    v.version, v.key_sha256
                ),
                Err(e) => {
                    eprintln!("Release verification failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--action") => return action_cli(&args[1..]),
        Some("--decky-state-restore" | "--decky-state-park" | "--decky-state-reapply")
            if matches!(args.len(), 3 | 4)
                && clover::valid_decky_state_id(&args[1])
                && matches!(args[2].as_str(), "settings" | "data")
                && (args.len() == 3 || args[3] == "--apply") =>
        {
            use clover::DeckyMove;
            let op = match args[0].as_str() {
                "--decky-state-park" => DeckyMove::Park,
                "--decky-state-reapply" => DeckyMove::Reapply,
                _ => DeckyMove::Restore,
            };
            if args.len() == 3 {
                println!(
                    "Plan: {}. Requires the exact stopped user service and absence of legacy services. No changes made.",
                    match op {
                        DeckyMove::Park =>
                            "Move only the verified restored directory back to the private backup",
                        DeckyMove::Reapply =>
                            "Move the same verified parked directory back into a missing destination, without overwriting anything",
                        DeckyMove::Restore =>
                            "Restore only the selected data into a missing directory without overwriting anything",
                    }
                );
                return ExitCode::SUCCESS;
            }
            return match clover::decky_state_restore(&args[1], &args[2], op) {
                Ok(path) => {
                    println!("Verified Decky data: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("--decky-state-backup" | "--decky-state-rehearse") => {
            let tail = &args[1..];
            let target = if args[0] == "--decky-state-backup" {
                match tail {
                    [] | [_] if tail.is_empty() || tail[0] == "--apply" => None,
                    _ => return ExitCode::from(2),
                }
            } else {
                match tail {
                    [id] | [id, _]
                        if clover::valid_decky_state_id(id)
                            && (tail.len() == 1 || tail[1] == "--apply") =>
                    {
                        Some(id.as_str())
                    }
                    _ => return ExitCode::from(2),
                }
            };
            if args.last().map(String::as_str) != Some("--apply") {
                println!(
                    "Plan: Copy only Decky settings and runtime data into a new private directory. No service or plugin code will be touched. No changes made."
                );
                return ExitCode::SUCCESS;
            }
            return match clover::decky_state_snapshot(target) {
                Ok(path) => {
                    println!("Verified private Decky data copy: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("--clover-order-plan") if args.len() == 2 => {
            match clover::firmware::plan_first(&args[1]) {
                Ok(plan) => {
                    let sequence = |ids: &[u16]| {
                        ids.iter()
                            .map(|n| format!("Boot{n:04X}"))
                            .collect::<Vec<_>>()
                            .join(" → ")
                    };
                    println!("Clover: Boot{:04X}", plan.clover);
                    println!("Current BootOrder: {}", sequence(&plan.before));
                    if plan.before == plan.after {
                        println!("Clover is already first in BootOrder.");
                    } else {
                        println!("Proposed BootOrder: {}", sequence(&plan.after));
                    }
                    if let Some(next) = plan.next {
                        println!("BootNext: Boot{next:04X} (unchanged; takes priority once).");
                    }
                    println!("Read only. No firmware or disk changes.");
                }
                Err(e) => {
                    eprintln!("Cannot generate a verified Clover order plan: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        Some("--inspect") if args.len() == 2 || (args.len() == 3 && args[2] == "--en") => {
            if args[1] == "watt-legacy-anchor" {
                println!("{}", steamdeck_toolbox::watt_legacy_anchor::inspect());
                return ExitCode::SUCCESS;
            }
            if args[1] == "decky-user-retirement" {
                println!("{}", decky_retirement::user::inspect(args.len() == 3));
                return ExitCode::SUCCESS;
            }
            if args[1] == "decky-retirement" {
                print!("{}", decky_retirement::report(args.len() == 3));
                return ExitCode::SUCCESS;
            }
            if args[1] == "decky-services" {
                print!("{}", decky_status::report(args.len() == 3));
                return ExitCode::SUCCESS;
            }
            let view = match args[1].as_str() {
                "system" => View::System,
                "flatpak" => View::Flatpak,
                "caches" => View::Caches,
                "manage" => View::Manage,
                "advanced" => View::Advanced,
                "gaming" => View::Gaming,
                "decky-store" => View::DeckyStore,
                "clover" => View::Clover,
                "device" => View::Device,
                _ => {
                    eprintln!("Expected system, flatpak, caches, manage, advanced or gaming.");
                    return ExitCode::from(2);
                }
            };
            let data = report(view);
            print!("{}", if args.len() == 3 { data.en } else { data.zh });
        }
        None => {
            let alias = env::args_os().next().is_some_and(|arg| {
                std::path::Path::new(&arg)
                    .file_name()
                    .is_some_and(|name| name == "clover-settings")
            });
            return run_gui(alias);
        }
        Some("--clover-settings") if args.len() == 1 => return run_gui(true),
        _ => {
            eprintln!("Unknown arguments. See --help.");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

fn run_gui(clover_only: bool) -> ExitCode {
    if clover_only && !system::BuildArchitecture::current().allows_platform_tools() {
        eprintln!("Clover settings are unavailable on this build architecture.");
        return ExitCode::FAILURE;
    }
    #[cfg(feature = "gui")]
    {
        if let Err(error) = gui(clover_only) {
            eprintln!("Unable to open the desktop UI: {error}. Try --inspect system.");
            return ExitCode::FAILURE;
        }
        ExitCode::SUCCESS
    }
    #[cfg(not(feature = "gui"))]
    {
        let _ = clover_only;
        eprintln!("This build has no desktop UI. Try --inspect clover.");
        ExitCode::FAILURE
    }
}

#[cfg(all(test, feature = "gui"))]
mod render_tests {
    use super::*;
    use slint::{
        ComponentHandle, PhysicalSize, Rgb8Pixel,
        platform::{
            Platform, PlatformError, WindowAdapter, set_platform,
            software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        },
    };
    use std::rc::Rc;

    struct Headless(Rc<MinimalSoftwareWindow>);
    impl Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn user_service_menu_requires_supported_host_and_keeps_migration_actions_separate() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = Toolbox::new().unwrap();
        gui.set_page(5);
        assert_eq!(gui.invoke_decky_service_action(6), -1);
        gui.set_decky_service_supported(true);
        for (idx, op) in [23, 24, 25, 26, 94, 95, 115, 116, 117, 118]
            .into_iter()
            .enumerate()
        {
            assert_eq!(gui.invoke_decky_service_action(idx as i32), op);
        }
        assert_eq!(gui.invoke_decky_service_action(10), -1);
        gui.set_limited_architecture(true);
        assert_eq!(gui.invoke_decky_service_action(8), -1);
    }

    #[test]
    fn asklink_menu_follows_presence_and_architecture() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window.clone()))).is_ok());
        let gui = Toolbox::new().unwrap();
        gui.set_page(3);
        gui.show().unwrap();
        window.set_size(PhysicalSize::new(930, 610));
        for (state, allowed) in [
            ("empty", vec![12]),
            ("staged", vec![13, 14, 21, 24]),
            ("installed", vec![13, 22, 23]),
            ("parked", vec![13, 15, 24]),
            ("unavailable", vec![]),
        ] {
            gui.set_asklink_state(state.into());
            let options = || {
                (12..=15)
                    .chain(21..=24)
                    .filter(|&i| gui.invoke_remote_available(i))
                    .collect::<Vec<_>>()
            };
            assert_eq!(options(), allowed);
            gui.set_limited_architecture(true);
            assert!(options().is_empty());
            gui.set_limited_architecture(false);
        }
        for english in [false, true] {
            gui.set_english(english);
            for page in [3, 4, 7] {
                gui.set_page(page);
                let mut pixels = vec![Rgb8Pixel::default(); 930 * 610];
                window.request_redraw();
                assert!(window.draw_if_needed(|renderer| {
                    renderer.render(&mut pixels, 930);
                }));
                assert!(pixels.iter().any(|p| p.r != pixels[0].r));
            }
        }
    }

    #[test]
    fn clover_live_controls_require_listed_writable_mount_and_clover_page() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = Toolbox::new().unwrap();
        gui.set_page(7);
        assert!(!gui.get_clover_live_available());
        let mounts = Rc::new(slint::VecModel::from(vec![
            slint::SharedString::from("[ EFI ]"),
            "/esp".into(),
        ]))
        .into();
        gui.set_clover_mounts(mounts);
        assert!(gui.get_clover_live_available());
        let mounts = gui.get_clover_mounts();
        let id = "clover-settings-Opened1";
        assert!(clover_target_available(7, &mounts, &format!("/esp|{id}")));
        assert!(!clover_target_available(7, &mounts, &format!("/efi|{id}")));
        assert!(!clover_target_available(7, &mounts, "/esp-unsupported"));
        assert!(!clover_target_available(
            7,
            &mounts,
            &format!("[ EFI ]|{id}")
        ));
        assert!(!clover_target_available(4, &mounts, &format!("/esp|{id}")));
        gui.set_page(4);
        assert!(!gui.get_clover_live_available());
    }

    #[test]
    fn full_clover_controls_do_not_require_an_existing_clover_config() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window))).is_ok());
        let gui = Toolbox::new().unwrap();
        gui.set_page(7);
        assert!(!gui.get_clover_vendor_available());
        assert!(!gui.get_clover_live_available());
        let vendor = Rc::new(slint::VecModel::from(vec![
            slint::SharedString::from("[ EFI ]"),
            "/efi".into(),
        ]))
        .into();
        gui.set_clover_vendor_mounts(vendor);
        assert!(gui.get_clover_vendor_available());
        assert!(!gui.get_clover_live_available());
        let targets = gui.get_clover_vendor_mounts();
        let test = "/efi|clover-vendor-Abc123|esp-files-Xyz123";
        assert!(clover_target_available(7, &targets, test));
        assert!(!clover_target_available(
            7,
            &targets,
            "/esp|clover-vendor-Abc123|esp-files-Xyz123"
        ));
        let plan = Action::parse("clover-vendor-install-new", flatpak::Scope::User, test).unwrap();
        assert!(plan.plan(true).contains("secondary ESP /efi"));
        assert!(plan.plan(false).contains("次要 EFI 分区 /efi"));
        assert!(Action::parse("clover-vendor-install-new", flatpak::Scope::System, test).is_err());
        gui.set_english(false);
        assert!(gui.get_clover_vendor_available());
        gui.set_page(4);
        assert!(!gui.get_clover_vendor_available());
    }

    #[test]
    fn appearance_presets_render_distinct_window_backgrounds() {
        use steamdeck_toolbox::preferences::Theme;
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        assert!(set_platform(Box::new(Headless(window.clone()))).is_ok());
        let gui = Toolbox::new().unwrap();
        gui.show().unwrap();
        const WIDTH: usize = 930;
        const HEIGHT: usize = 610;
        window.set_size(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
        let mut pixels = vec![Rgb8Pixel::default(); WIDTH * HEIGHT];
        for theme in Theme::all() {
            apply_theme(&gui, theme);
            window.request_redraw();
            assert!(window.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, WIDTH);
            }));
            let Rgb8Pixel { r, g, b } = pixels[6 * WIDTH + 6];
            assert_eq!(
                (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
                theme.style().background,
                "Theme {}",
                theme.id(),
            );
        }
    }

    #[test]
    fn bundled_font_renders_the_chinese_subtitle_without_a_display() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        if set_platform(Box::new(Headless(window.clone()))).is_err() {
            panic!("could not initialize test software renderer");
        }
        let gui = Toolbox::new().unwrap();
        gui.set_english(false);
        apply_theme(&gui, steamdeck_toolbox::preferences::Theme::default());
        gui.show().unwrap();
        const WIDTH: usize = 930;
        const HEIGHT: usize = 610;
        window.set_size(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
        window.request_redraw();
        let mut pixels = vec![Rgb8Pixel::default(); WIDTH * HEIGHT];
        assert!(window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, WIDTH);
        }));
        let ink = (49..73)
            .map(|y| {
                pixels[y * WIDTH + 24..y * WIDTH + 306]
                    .iter()
                    .filter(|p| p.r > 90 && p.g > 90 && p.b > 90)
                    .count()
            })
            .sum::<usize>();
        assert!(
            ink >= 105,
            "Chinese subtitle rendered only {ink} pixels in its expected crop"
        );
    }
}
