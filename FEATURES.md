# 旧版功能对照

目标是把常用能力做成可维护、可验证的模块，不把旧版的中英 Bash 脚本重新包进二进制。
适配对象为 SteamOS 系统，而非单一 Steam Deck。硬件相关能力以设备检测与实测记录为准。

| 旧版功能 | 0.2.0-beta.25 状态 |
|---|---|
| 系统概览、识别多个 Steam 游戏库 | 已迁移，SD 卡路径需实机验收。 |
| 常用 Flatpak 软件、列表、更新与卸载 | 软件库支持按范围搜索、隐藏已安装项、勾选批量安装与卸载、同产品 ID 回退和 Fcitx 中文附加包。已加入 Flathub 稳定版在线搜索及已装应用的安全桌面快捷方式。 |
| Flatpak 镜像、系统源修复 | 可添加官方 Flathub，并切换四个旧版镜像或恢复官方源。分用户/系统范围，保留 GPG，刷新失败会尝试恢复原地址；不改其他源或 SteamOS 系统包源。 |
| GE-Proton | 原生与 Flatpak Steam 分范围识别、校验安装和卸载 GE-Proton、CachyOS SLR、DW Proton；仅选稳定 x86_64 版本，不跨目录写入。 |
| Steam 着色器与兼容数据维护 | 按 App ID 查看和可逆移出两种缓存；永久清理仅限已验证备份，删除 Proton 前缀需额外确认存档风险。 |
| 双语与主题、自动更新 | 中英文、深浅色记忆已迁移；未迁移扩展主题、在线自动更新。 |
| 游戏平台 | 游戏平台页可为当前用户从 Flathub 安装、打开 Heroic 和 Lutris，并打开上游设置指南；Ubisoft Connect、Epic Games、Battle.net 可通过本机 Wine 安装官方启动器，并启动、移出或恢复各自的独立前缀；不代为登录，厂商安装器仍需在 SteamOS 实机验收。 |
| Flatpak 游戏图形扩展 | 用户版 Flatpak Steam 可安装运行时匹配的 LSFG-VK，撤销仅针对工具箱有记录的同一部署；不代为配置游戏。原生 LSFG-VK 可暂存、移出、恢复固定官方包；不全局启用。 |
| Decky 与 ToMoon/Freedeck/LSFG-VK/Framegen、小黄鸭 | Decky 常见安装位置和插件清单已迁移；可对已有安装中的普通插件从已校验本地 ZIP 或官方稳定目录安装、更新，也可移出与恢复。支持非 root Decky 用户服务安装、启动、停用和卸载；不含系统级 Decky 安装迁移、自定义商店或需要提权与额外二进制的插件。Decky 可按[项目原始说明](https://github.com/SteamDeckHomebrew/decky-loader)安装；工具箱不会执行第三方安装脚本。 |
| 网络加速器、Watt Toolkit 证书、远程工具 | 目录含 RustDesk/Remmina；KDE KRDC 提供用户级安装、客户端启动和保留设置卸载，不开启被控端；Watt Toolkit 支持官方 Linux 包的私有安装、启动、移出和恢复。不修改系统证书或代理。 |
| Clover / 引导修复、共享盘 fstab、NTFS 修复 | 有只读检查。NTFS 共享盘支持 UUID 识别、UDisks 会话只读挂载、受控卸载、只读检查、fstab 私有副本演练及经系统授权的只读持久登记与定向撤销；Clover 可检查常见挂载位置，备份整个 Clover 目录（含驱动和主题）并校验、演练恢复；Clover 安装/引导顺序写入与 NTFS 实际修复未迁移。独立设置支持超时、默认卷、主题草稿；图形和命令行可在已可写的 EFI 上经确认应用单个配置并在同次挂载内撤销。未识别 Windows 引导时隐藏专用操作。 |
| Swap/ZRAM、设备与扳机校准、Hosts 清理 | Swap/ZRAM 状态可读，ZRAM 可导出保守/均衡草稿；符合条件的既有 ZRAM 单元可在当前会话暂停与恢复。Swap 文件与持久设置尚待迁移。Steam Deck 可打开系统自带的摇杆/扳机校准；Hosts 仅生成精确清理草稿，不写系统文件。 |

旧版入口在确认替代方案之前保留。
