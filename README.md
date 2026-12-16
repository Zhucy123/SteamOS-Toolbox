# SteamOS Toolbox

> **当前分支：GTK 经典版 · `compat/legacy-ui`**
> 想用原版 Steam Deck 工具箱界面，请看 [经典版构建、启动与 42 个入口的实际范围](classic/README.md)，构建命令为 `bash ci/build-classic.sh`。下文介绍主线 Slint 版，原来的构建命令不会切换到经典版。

为 SteamOS 桌面模式提供软件管理、游戏库备份、Proton 管理和系统维护。界面使用 Rust 和 Slint 开发，支持简体中文、English、深色和浅色主题。

**当前版本为 `0.2.0-beta.119`，处于测试阶段。** 主要面向 x86_64 SteamOS。已在 Steam Deck 上验证桌面交互，其他机型按硬件和系统能力开放功能。ARM64 仅有有限功能的试用构建。详见[设备兼容性](COMPATIBILITY.md)。

## 快速开始

### 已有构建包

1. 进入 SteamOS 桌面模式，把与你的设备架构匹配的构建包解压到固定目录。
2. 用普通用户双击 `steamos-toolbox`，或在该目录运行 `./steamos-toolbox`。
3. 在首页核对设备和可用空间。执行操作前，先看预览中的应用、游戏库或磁盘分区。

KDE 任务栏未显示图标时，可在同一目录运行一次 `./steamos-toolbox --register-desktop-icons --apply`，再重新打开窗口。无需以管理员身份运行桌面程序。

### 从源码构建

在配好 Rust 稳定版、Cargo 和 Linux 编译工具的环境中，从仓库根目录运行

```sh
bash ci/build-local.sh
./dist/steamos-toolbox
```

后续构建继续更新同一个 `dist/` 目录。这个命令仅构建桌面程序。需要独立管理员助手和交接归档时，请参阅下方开发与发布手册。

## 功能导航

| 想做什么 | 在哪里找 |
| --- | --- |
| 安装、启动、更新或卸载 Flatpak，查看用户与系统范围 | 软件中心 → 软件库 / 已安装 |
| 配置 Flathub、远程工具和桌面快捷方式 | 软件中心 → 软件源 / 专用工具 |
| 查看缓存占用，备份着色器和兼容前缀 | 游戏管理 → 选择游戏库与游戏 |
| 管理原生或 Flatpak Steam 的兼容层 | Proton |
| 管理游戏启动器、图形扩展与 Decky 插件 | 游戏平台 |
| 找回已移出的数据，查看任务结果 | 恢复备份 / 任务中心 |
| 查看 NTFS 挂载状态、登记只读挂载 | 高级工具 → 修复互通盘 |
| 检查 NTFS、导出 Windows 数据卷修复脚本 | 高级工具 → 修复磁盘写入错误 |
| 查看内存、系统引导和设备工具 | 高级工具 → ZRAM / EFI 引导 / Clover / 设备与 Hosts |

窄窗口使用顶部导航，Proton 和游戏平台入口收在游戏管理中。拖动标题或左上角图标可以移动窗口，双击可最大化或还原。

**操作边界**　备份游戏前请先退出 Steam 和游戏。移出缓存通常不会立即释放空间。NTFS 工具不会直接向实际分区写入修复数据，导出的修复脚本需要在 Windows 中另行核对和确认。引导和系统配置操作有额外前提，先阅读[功能范围和限制](FEATURES.md)。

## 使用手册

| 手册 | 内容 |
| --- | --- |
| [桌面使用与旧版迁移](docs/desktop.md) | 窗口、主题、快捷方式、任务记录与偏好导入 |
| [软件中心与远程工具](docs/apps.md) | 软件源、Flatpak、远程桌面、Watt Toolkit 与 Hosts |
| [游戏库、兼容层与 Decky](docs/games.md) | 备份、Proton、启动器、图形扩展和插件 |
| [互通盘与磁盘写入错误](docs/disks.md) | NTFS 检查、只读挂载与 Windows 恢复 |
| [ZRAM 与 Swap](docs/memory.md) | 会话操作、下次启动配置和撤销 |
| [Clover 与 EFI](docs/boot.md) | 启动诊断、备份、迁移和回退 |
| [命令行参考](docs/cli.md) | 查看系统状态与预览操作 |
| [开发与验证](docs/development.md) | 目录结构、构建依赖、测试和兼容性检查 |
| [离线交接与签名更新](docs/release.md) | 归档、签名验证、安装与回退 |

## 项目资料

[当前功能](FEATURES.md) · [旧版迁移对照](PARITY.md) · [验收清单](TEST-PLAN.md)

<!-- source-only -->
[开发进度](PROGRESS.md) · [路线图](ROADMAP.md)
<!-- /source-only -->

项目使用[木兰宽松许可证第 2 版](LICENSE)。Slint 与内置字体的许可见 `licenses/`。
