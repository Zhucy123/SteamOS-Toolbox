# 当前功能

SteamOS Toolbox 是面向 **x86_64 SteamOS 桌面模式**的 Rust + Slint 重写版，包括 Steam Deck 与受支持的其他设备。运行界面不用安装 Python、GTK 或 VTE；Flatpak、Wine、UDisks 等是对应功能的可选条件，不是启动要求。适用范围见 [COMPATIBILITY.md](COMPATIBILITY.md)。

| 模块 | 可以做什么 | 关键限制 |
|---|---|---|
| 软件库 | 分用户与系统管理 Flatpak；本地目录、Flathub 在线精确搜索、批量安装卸载、四种镜像、官方源及桌面快捷方式 | 不禁用签名校验，也不改 SteamOS 软件包源 |
| Steam 游戏库 | 发现内置与已挂载外置库；按游戏备份、恢复和定向清理着色器、Proton 前缀 | 永久清理只针对经核验的工具箱备份；删除前缀备份有存档风险 |
| 兼容层和游戏平台 | 按原生或 Flatpak Steam 管理 GE-Proton、CachyOS SLR、DW Proton；安装 Heroic/Lutris；通过本机 Wine 管理厂商启动器各自的前缀 | 不覆盖外部版本；厂商登录与实际游戏启动须上机检查 |
| Decky 和帧生成 | 插件管理与数据备份；非 root 用户加载器的安装、停用、更新和回退；旧标准系统服务的诊断和受控退役；正版 Lossless Scaling 的 Steam 入口 | 系统单元支持固定双版本安装、更新、回退、归档和恢复，仅限禁用状态。实际启用和插件运行待验证 |
| 远程与网络 | 用户版 KRDC、AnyDesk Flatpak、AskLink 固定版菜单安装与卸载、Watt Toolkit；内置 RustDesk/Remmina 目录；部分厂商官方网页入口 | 打开网页不等于安装。不会开启远程被控服务、全局代理或信任未知证书 |
| Clover / EFI | EFI 备份、草稿、目录迁移和限条件回退；使用官方候选迁移内置主题和安全静态默认卷，保持手动选择；可以显式修改既有 UEFI 启动顺序 | 不从菜单出现推断实际系统能启动；主 EFI 仅限直接引导 SteamOS 时交换经核验的 Clover 目录，未验证真实引导及全部旧自定义配置 |
| Windows 互通盘 | NTFS 只读挂载和登记、命中已知休眠标记时提示；修复可丢弃镜像副本中的部分引导区损坏，导出 Windows 核对及修复脚本 | SteamOS 端不写真实 NTFS 盘、不清除 Windows 休眠状态。Windows 离线修复另需确认；无已知标记不等于可安全写入 |
| 虚拟内存 | ZRAM 与 Swap 诊断，空白系统可离线安装固定 ZRAM 生成器；符合前置条件时设置下次启动、撤销和恢复；共享 Btrfs 使用已准备的独立 Swap 子卷 | 不切换当前普通磁盘 Swap；不在系统子卷安装 Swap，不绕过 SteamOS 只读系统 |
| 应用自身 | 简体中文和英文、13 套主题、导入旧界面偏好；已签名桌面包的显式更新和回退，可启用启动时的签名检查 | 默认不联网，也不自动安装；无正式发布公钥或更新频道 |

对照每个旧操作的迁移及未验证项见 [PARITY.md](PARITY.md)。开始实机验收前先看 [TEST-PLAN.md](TEST-PLAN.md)，不要在日用磁盘或主 EFI 上制造故障。
