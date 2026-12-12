# SteamOS Toolbox 重构进度

更新于 2026-12-12。当前工作树为 **0.2.0-beta.104，本地 x86_64 候选，尚未完成旧版全部功能迁移或正式发布**。主线保留 Rust 和 Slint，按系统、架构和硬件能力提供操作。日用功能走普通用户入口，系统配置由独立助手处理。设备相关写入先使用可丢弃环境验证。

## 本轮变化及证据

| 模块 | 已实现和已验证 | 仍需核验 |
|---|---|---|
| 远程工具 | AnyDesk 和 KRDC 的 Flathub 用户版安装、更新、启动和卸载。命令参数和拒绝分支用模拟 Flatpak 验证。临时 HOME 另用 Flatpak 安装真实 AnyDesk 应用本体，工具箱卸载后测试设置仍在。固定 AskLink 4.4.2.6 的原包核验、菜单登记与撤下、校验启动入口、可逆移出和永久清理 | 未启动远控程序、未连线。AnyDesk 完整运行库安装及更新、AskLink 跨版本升级、旧便携版迁移需另验 |
| Decky | 禁用的系统单元支持固定 3.3.0、3.3.1 安装、升级、回退、归档及恢复。离线测试核对两份上游文件及单元文本 | 系统服务启用、Steam CEF、实际运行和插件适配。单元以普通账号运行 |
| ZRAM 和 Swap | 支持特定空白系统离线安装和移除固定生成器，首配、撤回与组件检查使用临时根目录。另用临时文件验证真实 Swap 头和损坏识别 | 未切换真实交换区。重启效果、OS 更新后的共存和撤回待验 |
| 主 EFI | 限制在原生 SteamOS 首位启动且备份匹配的分区交换 Clover 目录。KVM 内用独立 FAT32 镜像和 5176 官方 ZIP 验证目录交换、回退、拒绝文件变动。固件条件用模拟数据单测 | 未在真实 EFI 分区写入，未验证真实固件启动和断电恢复 |
| Windows 数据盘 | 按 GPT 与 NTFS 双标识导出 Windows 脚本。PowerShell 模拟存储验证识别、扫描、确认修复和拒绝分支 | 未在 Windows 真盘执行。SteamOS 不写真实 NTFS 分区或清除休眠 |
| 打包 | 从程序读取版本并核对管理员助手，修正旧工作流包名。发布配置 220 项常规测试通过。增加虚拟 KWin、Windows 模拟、ZRAM、Swap 及 Decky 固定包检查 | 每份归档以配套 `verification.tsv` 为准。虚拟会话不覆盖真实设备交互、非 Deck 和原生 ARM64 |

## 剩余工作及依赖

- [ToDesk Linux](https://www.todesk.com/linux.html) 的 Arch 下载本次返回验证网页，无法核验真实归档。UU、迅游和奇游的安装入口包含提权或动态下载，还缺可独立核验的固定组件和完整撤销步骤。没有执行这些脚本。官网链接不计作安装。
- [ToMoon v0.2.8](https://github.com/YukiCoco/ToMoon/releases/tag/v0.2.8) 的插件声明要求 root，与当前普通用户执行路径不匹配。Freedeck 仍不列为可分发插件。
- Windows 休眠应先在 Windows 恢复，再完整关机。目前保留 Windows 端确认修复路线。系统级 Decky 的完整启用和插件运行、真实引导和硬件验证仍需专用环境。
- 未配置正式签名密钥或更新频道。本轮只打包 x86_64，未重建 ARM64 预览。按 [TEST-PLAN.md](TEST-PLAN.md) 分开记录 Steam Deck、其他 SteamOS 设备和 ARM64。后续若修改程序要为新包重跑检查，不复用旧包成绩。

## 早期候选的历史记录

| 项目 | 已验证结果 | 不代表 |
|---|---|---|
| x86_64 候选 | [`7bd41af`](https://github.com/Zhucy123/SteamOS-Toolbox/commit/7bd41afaed45204f928fd464a9f6144d79a188f7) 的归档要求 glibc 2.34；解包后应用和管理员助手均用 Ubuntu 22.04 的运行库启动。通过 214 项发布测试、无窗口 Slint 渲染，以及临时签名下的离线安装和更新回滚。 | 最新候选的 X11 / Wayland 实际窗口、SteamOS 真机、生产签名。 |
| ARM64 预览 | [`41218a8`](https://github.com/Zhucy123/SteamOS-Toolbox/commit/41218a8348d55287b0aa56c1fcfbc15b3286f6b3) 生成 AArch64 独立归档。QEMU 模拟 Ubuntu 22.04 下通过命令行和 Flatpak 安装预览；Clover、Decky 等 x86_64 专属操作被拒绝，不打包管理员助手。归档 SHA-256：`8336f991aed91f5f2ceda959d4be5ce356739b3ff34d22f36872d512660126d0`。 | 原生 ARM64、实际窗口、Steam Frame 或其他 SteamOS 设备兼容。 |
| 既有迁移 | 通用 Flatpak 软件库、Steam 多库缓存和 Proton 管理已迁移；另有 Decky 用户服务可逆迁移、次要 EFI 上的 Clover 安装与撤回、NTFS 只读诊断及镜像演练、可逆的 Btrfs Swap 配置。各项的验证环境不同，详见 [PARITY.md](PARITY.md)。 | 系统级 Decky、主 EFI 整包重装或真实 NTFS 写入修复。 |
| 交付记录 | [`18b7187`](https://github.com/Zhucy123/SteamOS-Toolbox/commit/18b7187d7c3dab01834963d40e8096421a7cb209) 加入与包摘要、源码树绑定的本地 x86_64 验收表，区分通过、跳过、未测试。 | 把旧包的测试结果计入新包，或把验收表当作正式签名。 |
