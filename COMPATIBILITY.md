# SteamOS 适用范围

## 目标不是某一种掌机

| 环境 | 状态 |
|---|---|
| SteamOS x86_64 桌面模式 | 本项目的主要目标。先按发行版、软件能力和设备识别，再决定具体操作是否可用。 |
| Steam Deck 的 SteamOS | 属于目标范围，也是设备专属功能的一种来源。 |
| 非 Steam Deck 的 x86_64 SteamOS（例如 Legion Go S） | 同样属于目标范围。没有经过该机型实机验证的功能，不承诺已经兼容。 |
| Linux ARM64（aarch64） | 私有试用构建：系统和应用清单、基础报告、通用 Flatpak 软件管理。仅验证原生 ARM64 Ubuntu 桌面构建与启动，不代表 Steam Frame 或其他 SteamOS ARM64 硬件已兼容。 |
| 其他架构 | 无预编译包；x86_64 构建不是通用二进制。 |
| Bazzite、其他 Linux | 部分通用操作可能可用；不作为 SteamOS 本身，也不是当前主要验收目标。 |

设备能否安装 SteamOS 由 Valve 说明，不由工具箱决定。 [Valve 的 Steam Frame 规格](https://store.steampowered.com/hardware/steamframe)列出的 ARM64 不是 x86_64。ARM64 构建有单独包与校验文件，不包含管理员工具，也不启用 Clover、Decky、Proton 安装、系统写入或现有 x86_64 签名更新通道。参见 [Valve 的 SteamOS 安装与修复说明](https://help.steampowered.com/en/faqs/view/65B4-2AA3-5F37-4227)。Wayland 与 X11 取决于本机图形环境。发版 CI 用实际归档在独立运行环境测试两种图形会话，并生成中文截图，具体结果以对应版本运行记录为准。内置简体中文界面字形，无需另外安装中文字体以显示固定界面。

## 功能按什么判断

- **系统识别**：使用 `os-release` 的发行版 ID 和版本。硬件信息单列，不用 Steam Deck 型号、系统名称或 `ID_LIKE` 代替 SteamOS 发行版 ID。
- **Steam 库和缓存**：基于当前用户的 Steam 安装与库配置，不要求用户名叫 `deck`，也不假定设备有 SD 卡插槽。
- **Flatpak**：只有安装相应命令且具备当前范围的权限时才可操作。兼容层安装明确区分已验证的原生 Steam 和 Flatpak Steam，不跨目录写入。
- **Decky 和厂商组件**：分别探测现有安装与上游支持条件。通用界面可用，并不等于该组件支持本机。
- **校准、控制器、EFI、固件和分区**：按可识别的设备和明确前置条件启用。未知或不支持时不执行其他机型的步骤；任何持久 NTFS 或 ZRAM 运行时操作须显式选择并满足系统授权。

## 怎么标记验证结果

分别记录系统版本、硬件型号、图形会话和测试范围。区分代码检查、自动化夹具、虚拟机和真实设备。发版前至少分别检查一台 Steam Deck 和一台非 Steam Deck 的 x86_64 SteamOS 设备；没有做过的测试留作待验证，不依据 CI 或一台设备推断其余机型。
