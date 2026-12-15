# 旧版功能执行核对表

[逐项 CSV](legacy-execution-matrix.csv) · 旧版 [2.2.3，2bc3e2d](https://github.com/Zhucy123/steamdeck_toolbox/blob/2bc3e2d20f17ad4603fdf8f309124cd237a64639/steamdeck_gui.py#L3998) → 新版 基线 a39c79c，复核至 6677926（含存储菜单与 Watt 快捷方式）。

**42 个菜单叶项，不代表 42 项都能在 Steam Deck 上完成。** 旧版分类树有 40 项，双系统另插入 `fix_boot`、`fix_shared_disk`（19818–19819 行）。其中四项转入 GTK 原生窗口，另外 38 项交给脚本。按稳定功能 ID 逐项对照；安装与卸载分开，组标题不计入。对照时仅解析旧源码，没有运行旧脚本。

## 从 a39c79c 到本轮复核

桌面专用入口从 19 项增至 22 项：`clear_hosts_cache` 新增系统清理与还原，`emergency_steam_reset` 和 `emergency_gamescope_reset` 新增可逆操作。两个重置都只处理列明的用户文件，故后端仍归入 **partial**。另外，`install_tomoon_uninstall` 经核对改为 **missing**：旧插件要求 root，通用移出操作在检查清单时也会拒绝。后端数字是功能核对，不是测试通过率。

- **未配置的 Steam Deck 仍不能执行系统写入。** `clear_hosts_cache` 和 `adjust_swap` 的授权操作要求 x86_64 SteamOS 普通用户、系统 pkexec 及图形 polkit 代理。管理员必须通过可靠软件包或系统镜像独立验证签名或可信构建来源，再将助手部署到 `/usr/lib/steamos-toolbox/steamos-toolbox-admin`。桌面会核对路径、所有者和权限，在请求授权前比对同版本及 `--desktop-admin-protocol` 的单行值 `steamos-toolbox-desktop-admin/1`；这些检查不代替来源验证。见[部署与拒绝条件](desktop.md)。
- **同名页面有不同效果。** `adjust_swap` 的导出与写入启动配置分开，磁盘 Swap 先准备、再登记。`install_asklink` 增加核验后直接安装、可逆卸载及离线重装。`uninstall_plugin_store` 相关的 Decky 数据备份、演练和仅限已停受管服务的回迁互相独立。`clover_install_or_reinstall` 可核对具体 ESP 后执行受限写入；`fix_boot` 的 BootOrder 仍只限独立命令，未接到桌面。
- **证据等级。** [Decky 数据测试](../tests/decky_data.rs) 已用隔离 HOME 验证副本、排除插件、篡改拒绝及无受管服务时的拒绝。另见[用户重置](../tests/client_recovery.rs)、[镜像操作](../tests/storage_images.rs)和[授权边界](../src/admin_desktop/tests.rs)的测试契约。不以这些夹具证明真实固件、服务、厂商软件或设备已安装、运行正常。
- **上游核对仅为快照。** [ToMoon v0.2.8](https://github.com/YukiCoco/ToMoon/blob/v0.2.8/plugin.json) 声明 root。[Decky 稳定目录](https://plugins.deckbrew.xyz/plugins) 能找到 CheatDeck #76；[1.1.6 清单](https://github.com/SheffeyG/CheatDeck/blob/v1.1.6/plugin.json)和参数计划可核对，未运行发行包。[Freedeck N03 发布页](https://github.com/panyiwei-home/Freedeck/releases/tag/N03)的文件名与[包版本](https://github.com/panyiwei-home/Freedeck/blob/N03/package.json)不一致。所有这些都不能单独证明可安装。

## 读表方法

- **桌面与后端分开统计，两个数字不能相加。** 桌面按可达入口判定，后端按实际作用于目标的效果判定。后台能做但界面没有、生成文件但不应用、打开网页但不安装，均不算完整还原。
- Slint 的 `preview` 通常只负责传入参数。沿 [桌面执行器](../src/executor.rs) 的待确认对象、[Action 解析与执行](../src/actions.rs) 和具体处理函数追踪。命令行 [action_cli](../src/main.rs) 不加 `--apply` 只显示计划；[管理员助手](../src/bin/steamos-toolbox-admin.rs) 是独立程序，不能据此认定普通桌面进程有权限。
- CSV 使用 UTF-8。`menu_line`、`handler_line` 指旧中文菜单及处理函数或 GTK 类行号；`entry_keys` 用空格分隔操作名（可带 `:目标`，`admin:` 表示独立助手，`--` 表示顶层 CLI），**不是可直接复制执行的命令**。`evidence` 为 `src/` 下源文件和函数锚点。空白表示未找到相应入口，不表示无需验证。
- `deck_verified=not_verified`：本核对没有对该项取得逐项真机证据。类型解析、隔离测试、命令计划、程序成功启动都不能替代最终状态检查。

### 桌面入口

| desktop | 项数 | 解释 |
| --- | ---: | --- |
| `direct` | 22 | 有专用操作，可送达执行器 |
| `mixed` | 3 | 部分功能可执行，另有草稿或受限操作 |
| `generic` | 7 | 有通用入口，非产品专用 |
| `guide` | 5 | 仅打开说明或发布方网页 |
| `handoff` | 1 | 交由外部客户端完成 |
| `readonly` | 1 | 只读诊断或仅处理副本 |
| `absent` | 3 | 无对应桌面操作（不排除独立 CLI） |

### 后端实际能力（包括 CLI）

| backend | 项数 | 解释 |
| --- | ---: | --- |
| `execute` | 8 | 主要操作已接执行器，仍受环境条件限制 |
| `partial` | 22 | 执行范围不同、受限替代或仅部分实现 |
| `missing` | 9 | 未确认该产品或原功能能执行 |
| `readonly` | 2 | 对目标只读；不计导出、演练或反向操作 |
| `handoff` | 1 | 交接外部应用，无法在此核实最终安装 |

## 逐项差异

| 旧版 ID | 桌面 | 后端 | 不能据此推断的能力或差异 |
| --- | --- | --- | --- |
| `install_chinese_source` | direct | execute | 旧脚本实际改的是 Flathub，不是旧说明所说的 pacman。 |
| `adjust_swap` | mixed | partial | 磁盘仅 1/2/16 GiB；无旧 4/8/32 GiB 或自定义大小。ZRAM 为两种配置而非固定 2/4/8 GiB。不立即替换活动交换。 |
| `fix_disk_write_error` | readonly | readonly | 对原盘只读；未在 Linux 上解除休眠、强制修复或保证恢复可写。 |
| `clear_hosts_cache` | direct | execute | 未部署助手时不能改系统；不清空 hosts，也不刷新 DNS。 |
| `calibrate_joystick_stick` | direct | execute | 启动不等于完成校准，不伪造结果。 |
| `calibrate_joystick_trigger` | direct | execute | 启动不等于完成校准，不伪造结果。 |
| `steamdeck_cache_manager` | direct | partial | 不直接批量抹除任意前缀；兼容前缀可能含未同步存档。 |
| `ge_proton_manager` | direct | execute | 外部非托管安装不作无条件删除。 |
| `emergency_steam_reset` | direct | partial | 不强退、不删除整个 config、steamui 或存档，不自动重启。 |
| `emergency_gamescope_reset` | direct | partial | 不清理临时套接字、Steam PID 和整个界面目录；Steam 缓存单独处理。 |
| `clover_install_or_reinstall` | mixed | partial | 不是任意 EFI 分区的一键安装，不会自动添加引导项；主分区重装要求可独立核验的直接启动状态。 |
| `fix_boot` | absent | partial | 无桌面入口；不重建任意引导项，不改 BootNext 或 EFI 文件。 |
| `fix_shared_disk` | mixed | partial | 不直接编辑系统 fstab，不保证跨系统读写；导出回滚稿不代表已回滚。 |
| `install_plugin_store` | direct | partial | 非旧版 root 服务安装；不是所有插件都兼容非特权加载器。 |
| `uninstall_plugin_store` | direct | partial | 不递归删除 homebrew；旧系统单元仅限管理员受控迁移。演练不还原现用数据。 |
| `install_tomoon_install` | guide | missing | 无适配非特权加载器的已验证安装来源；网页不是安装。 |
| `install_tomoon_uninstall` | generic | missing | 没有可用的旧 root 插件卸载路径。 |
| `install_freedeck_install` | generic | missing | 未核验专用发行包和运行条件。 |
| `install_freedeck_uninstall` | generic | partial | 需根据实际目录选择；不对任意旧 root 插件执行强制删除。 |
| `install_decky_lsfg_vk_install` | direct | partial | 不能下载任意最新版；插件安装与图形运行库、单游戏激活并非同一动作。 |
| `install_decky_lsfg_vk_uninstall` | generic | partial | 需根据实际目录选择；不对任意旧 root 插件执行强制删除。 |
| `install_decky_framegen_install` | direct | partial | 不能下载任意最新版；插件安装与图形运行库、单游戏激活并非同一动作。 |
| `install_decky_framegen_uninstall` | generic | partial | 需根据实际目录选择；不对任意旧 root 插件执行强制删除。 |
| `install_cheatdeck_install` | generic | missing | 只核对到公开元数据及参数计划，未验证发行包、部署或运行，不计为已安装。 |
| `install_cheatdeck_uninstall` | generic | partial | 需根据实际目录选择；不对任意旧 root 插件执行强制删除。 |
| `install_anydesk` | direct | partial | 不等同于旧便携安装，不自动配置无人值守或系统服务。 |
| `install_todesk` | guide | missing | 无核验通过的 SteamOS 安装路径，不执行下载的系统脚本。 |
| `install_asklink` | direct | partial | 不接管或覆盖旧 /opt 系统包，不安装任意最新版、不设自启。 |
| `install_flatpak_apps_gui` | direct | execute | 旧版自动创建桌面入口；现需从已安装页主动创建。 |
| `install_yellow_duck_software` | handoff | handoff | 不分发应用副本、不删除游戏目录，不能视为已经安装。 |
| `install_third_party_platform` | direct | partial | 改用独立 Wine 前缀，非旧 Proton Experimental 共用前缀；不自动加到 Steam 或桌面。导出 EXE 不是安装。 |
| `uninstall_third_party_platform` | direct | partial | 不删除共用前缀、用户存档或任意 Steam 快捷方式。 |
| `install_uu_accelerator` | guide | missing | 未核验可用的厂商插件及完整性；不自动授权外部脚本以系统权限运行。 |
| `install_xunyou_accelerator` | guide | missing | 未核验可用的厂商插件及完整性；不自动授权外部脚本以系统权限运行。 |
| `install_qiyou_accelerator` | guide | missing | 未核验可用的厂商插件及完整性；不自动授权外部脚本以系统权限运行。 |
| `watt_toolkit_install` | direct | partial | 不包含向系统信任库写入证书。 |
| `watt_toolkit_trust_cert` | absent | readonly | 没有新增系统信任操作；移出旧证书不等于信任新证书。 |
| `watt_toolkit_uninstall` | direct | partial | 不清空任意用户数据或批量更改证书信任。 |
| `update_installed_apps` | direct | execute | 用户和系统分开处理；非 SteamOS 系统更新。 |
| `uninstall_anydesk` | direct | partial | 不清空所有远程控制数据或其他来源的安装。 |
| `uninstall_todesk` | absent | missing | 不能拿其他远程软件的卸载代替。 |
| `uninstall_other_flatpak_apps` | direct | execute | 不会自动删除旧版桌面快捷方式。 |

## 不计入 42 项的子选项

- `install_flatpak_apps_gui`：逐个核对旧版 `FLATPAK_CATALOG` 的 37 个产品，其候选 ID 和 Fcitx 5 中文附加包均能在 [新目录](../src/catalog.rs) 找到。QQ 有规范化 ID，Chromium 与 Chrome 分开。这里只证明目录与安装链存在，不保证每个 ID 此刻仍在 Flathub 上架。
- `install_chinese_source`：旧实现第 4879 行实际配置 **Flathub**，不是旧说明写的 pacman。官方、USTC、USTC 联通、USTC 移动、CERNET 分别保留。
- `adjust_swap`：旧版 Cryo、磁盘 Swap、ZRAM、重置分支不能仅靠一个 ZRAM 草稿算作还原。`ge_proton_manager` 包含 GE、CachyOS、DW；`install_third_party_platform` 包含 Ubisoft、Epic、Battle.net。详见 CSV 操作名。
- 中英及跟随系统语言、主题与更新机制不属于功能叶项。旧 13 款外观在 [偏好导入](../src/preferences.rs) 中归并为深浅两类，并未复刻旧布局。旧版支持、日志页及 VTE 外壳也不作为系统写操作计数。

## 剩余工作的优先级

1. **真机验证先于放宽权限**：对 `clear_hosts_cache`、`adjust_swap`、`fix_boot`、`clover_install_or_reinstall`、`fix_shared_disk` 分别核对无权限拒绝、目标身份、备份和反向操作。不要以模拟成功、启动子进程或导出文本作为系统已改变的证据。
2. **仍需验证软件包或安装路径**：`install_todesk`、`install_uu_accelerator`、`install_xunyou_accelerator`、`install_qiyou_accelerator`、`install_tomoon_install`、`install_freedeck_install`、`install_cheatdeck_install` 需逐个确认发行来源、版本、摘要、运行权限及适配条件。这里未确认可用包，不等于断言厂商从未发布。`uninstall_todesk` 和 `install_tomoon_uninstall` 还缺安全识别或回退旧系统安装的路径。
3. **没有等价的安全用户态操作**：`fix_disk_write_error` 的原盘强制修复、`watt_toolkit_trust_cert` 的系统证书信任、`uninstall_plugin_store` 的整目录删除不能由通用按钮放行。`install_yellow_duck_software` 需用户在 Steam 核对许可和最终安装状态。
