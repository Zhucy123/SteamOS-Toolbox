# 旧版完全替换清单

基准：旧版 `steamdeck_toolbox` 提交 `2bc3e2d20f17ad4603fdf8f309124cd237a64639`。从旧版 README 和实际入口核对；可用替代入口、只读预览、备份演练均不计为原操作完成。编译通过不等于在 SteamOS 实机上完成验收；Steam Deck 与非 Steam Deck 设备分别记录。

| 功能组 | 已重写的操作 | 要达到等价还需重写 |
|---|---|---|
| 软件库 | 按用户或系统列出、安装、批量卸载及更新；官方 Flathub 添加；四种镜像和官方源恢复；软件库本地搜索、范围过滤与勾选批量操作；同产品 ID 回退、Fcitx 中文附加包、Flathub 在线搜索与精确安装、用户桌面快捷方式 | 实机核验 |
| Steam 缓存 | 多库识别和占用统计；按 App ID 同盘备份、恢复、清理着色器和 compatdata；永久清理仅限工具箱已验证备份，前缀须单独确认存档风险 | 实机核验可移动游戏库和系统支持的文件系统 |
| Proton 兼容层 | 原生和 Flatpak Steam 的 GE-Proton、CachyOS SLR 和 DW Proton 稳定 x86_64，发现、发布摘要校验、核对后安装及卸载工具箱版本；DW 使用发布方链接的镜像 | 可独立验证的备用下载、外部版本的明确管理；实机启动 |
| Decky 与插件 | 已装插件清单；对普通完整 ZIP 做本地校验、安装、更新、移出与恢复；官方稳定目录的精确版本下载和校验；非 root Decky 用户服务安装、启动、停用、卸载；另有 Flatpak Steam 和原生 Steam 的 LSFG-VK 图形层管理（不是 Decky 插件；原生途径不自动启用） | 系统级 Decky 安装/卸载与已有服务迁移；ToMoon、Freedeck、LSFG-VK、Framegen 安装/更新/卸载；Lossless Scaling |
| 第三方平台 | 安装或启动 Heroic/Lutris；Ubisoft Connect、Epic Games、Battle.net 官方启动器的独立 Wine 前缀安装、发现、启动、移出和恢复 | 在 SteamOS 实机核验厂商安装与登录；评估无需手装 Wine 的兼容运行时（不复用旧版预制前缀） |
| 网络/远程 | RustDesk、Remmina 的 Flatpak 路线；官方 Watt Toolkit 的私有安装、启动、移出和恢复 | UU、迅游、奇游、Watt Toolkit 的证书操作与回滚、AnyDesk（官方便携包在当前开发环境无法读取验证）、ToDesk（官方 Linux 包要求系统集成）、AskLink，含相应卸载 |
| Clover / EFI | 标准挂载、固件启动顺序、当前/下次启动项与 GPT PARTUUID 的只读诊断；校验 GPT ESP 中的官方 Clover 并预览既有启动项置顶；完整 Clover 目录与整个 EFI 分区文件树的逐文件校验备份、私有恢复演练、挂载目标只读比对；CLI 首次安装已校验的独立 EFI/CLOVER 文件目录，以及同次挂载精确撤销；独立 Clover 设置入口及主题、超时、默认卷的私有草稿；已可写 VFAT 上经确认的单配置文件应用和同次挂载回滚（图形与 CLI） | 官方 Clover x86-64 发布文件已支持私有暂存、复核及虚拟机演练树；覆盖重装、实机启动验收、跨启动撤销；桌面授权应用与跨启动恢复；UEFI 顺序修复；原始分区镜像和实际恢复 |
| Windows 互通盘 / NTFS | Windows 引导证据决定专用 GUI 入口；NTFS 枚举、会话只读挂载、受控卸载、只读一致性检查，NTFS 3.1 脏标志单独诊断（主记录和镜像交叉核验），fstab 草稿、恢复副本、授权持久只读挂载和原样撤销 | SteamOS 实机验证重启与 systemd 自动挂载；休眠辨别和可验证修复；替代确认与安全回滚 |
| 虚拟内存 | Swap/ZRAM 诊断、ZRAM 草稿、系统受管既有 ZRAM 单元会话暂停与恢复；已有 zram0 的下次启动大小上限与定向撤销/恢复；已装生成器且空白系统支持初始 ZRAM 配置；ext4 的独立 Swap 文件准备、下次启动登记、撤销及重新登记 | CryoByte 模式、Btrfs Swap 文件、缺少系统生成器时的发行版级安装；处理断电、退出和空间不足 |
| 设备和系统杂项 | Steam Deck 原厂摇杆/扳机校准入口；Steam Hosts 精确清理草稿及私有备份；独立管理员命令支持定向应用及字节级撤销 | Deck 上验证实际校准；在真实 SteamOS 上验收 Hosts 文件及解析行为；非 Deck 不假定有 Valve 校准程序 |
| 工具箱自身 | 双语、深浅色及 11 套旧主题（Slint 配色与高对比大字，不复刻旧布局），通过 XDG 偏好记忆 | 自动更新检查、签名验包和可回滚的一键更新 |

系统写操作须在专门的隔离夹具或 VM 验证失败恢复，不在开发机或用户实机自动触发。最后统一核验 GUI、SteamOS 和正确的原功能；旧版仓库不改。
