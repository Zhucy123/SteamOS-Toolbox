# 旧版完全替换清单

基准：旧版 `steamdeck_toolbox` 提交 `2bc3e2d20f17ad4603fdf8f309124cd237a64639`。从旧版 README 和实际入口核对；可用替代入口、只读预览、备份演练均不计为原操作完成。编译通过不等于在 SteamOS 实机上完成验收；Steam Deck 与非 Steam Deck 设备分别记录。

| 功能组 | 已重写的操作 | 要达到等价还需重写 |
|---|---|---|
| 软件库 | 按用户或系统列出、安装、批量卸载及更新；官方 Flathub 添加；四种镜像切换和官方源恢复 | 旧版多候选 ID 回退与个别应用安装特例；补齐图形批量选择和隐藏已装项 |
| Steam 缓存 | 多库识别、占用统计；按 App ID 备份、恢复着色器 | 清理着色器备份并真正释放空间；对 compatdata 提供单独的存档提示、备份/恢复和确认清理 |
| GE-Proton | 原生 Steam 安装、发现、移除工具箱安装的版本；上游下载校验 | 旧版备用下载镜像、其他发行版（如原代码提供）、外部安装来源的安全管理 |
| Decky 与插件 | 已装插件清单；对普通完整 ZIP 做本地校验、安装、更新、移出与恢复 | Decky 安装与卸载；ToMoon、Freedeck、LSFG-VK、Framegen 安装/更新/卸载；Lossless Scaling |
| 第三方平台 | 安装或启动 Heroic/Lutris，引导进入上游 | Epic 官方启动器、Ubisoft Connect、Battle.net 的真实安装与卸载（不复用旧版预制个人前缀） |
| 网络/远程 | RustDesk、Remmina 的 Flatpak 路线 | UU、迅游、奇游、Watt Toolkit（含证书操作与回滚）、AnyDesk、ToDesk、AskLink，含相应卸载 |
| Clover / EFI | 标准挂载只读诊断；两个关键文件备份与恢复演练 | 安装/重装；引导配置与主题、超时、默认项；UEFI 顺序修复；完整备份和实际恢复 |
| Windows 互通盘 / NTFS | NTFS 枚举、只读挂载方案、fstab 私有备份和恢复副本 | 安装和卸载持久挂载；NTFS 脏标志检测与修复；替代确认与安全回滚 |
| 虚拟内存 | Swap/ZRAM 诊断、ZRAM 草稿 | CryoByte 模式、Swap 文件、ZRAM 实际安装/变更、清理与回滚；处理断电、退出和空间不足 |
| 设备和系统杂项 | — | 摇杆/扳机校准、Hosts 缓存清理 |
| 工具箱自身 | 双语与深浅色记忆 | 其余主题；自动更新检查、签名验包和可回滚的一键更新 |

系统写操作须在专门的隔离夹具或 VM 验证失败恢复，不在开发机或用户实机自动触发。最后统一核验 GUI、SteamOS 和正确的原功能；旧版仓库不改。
