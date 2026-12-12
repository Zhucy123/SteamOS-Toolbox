# SteamOS Toolbox 重构进度

更新于 2026-12-12（UTC+08）。**本轮已暂停，尚未完整交付。** 候选改动在私有分支 `migration/asklink-clover-local-batch`，未合入 `main`。目前没有定时续跑，也不需要中途实机测试。项目目标仍是面向 SteamOS 系统的 Rust + Slint 重写，不限于 Steam Deck。

## 已完成及验证范围

| 项目 | 已验证结果 | 不代表 |
|---|---|---|
| x86_64 候选 | [`7bd41af`](https://github.com/Zhucy123/SteamOS-Toolbox/commit/7bd41afaed45204f928fd464a9f6144d79a188f7) 的归档要求 glibc 2.34；解包后应用和管理员助手均用 Ubuntu 22.04 的运行库启动。通过 214 项发布测试、无窗口 Slint 渲染，以及临时签名下的离线安装和更新回滚。 | 最新候选的 X11 / Wayland 实际窗口、SteamOS 真机、生产签名。 |
| ARM64 预览 | [`41218a8`](https://github.com/Zhucy123/SteamOS-Toolbox/commit/41218a8348d55287b0aa56c1fcfbc15b3286f6b3) 生成 AArch64 独立归档。QEMU 模拟 Ubuntu 22.04 下通过命令行和 Flatpak 安装预览；Clover、Decky 等 x86_64 专属操作被拒绝，不打包管理员助手。归档 SHA-256：`8336f991aed91f5f2ceda959d4be5ce356739b3ff34d22f36872d512660126d0`。 | 原生 ARM64、实际窗口、Steam Frame 或其他 SteamOS 设备兼容。 |
| 既有迁移 | 通用 Flatpak 软件库、Steam 多库缓存和 Proton 管理已迁移；另有 Decky 用户服务可逆迁移、次要 EFI 上的 Clover 安装与撤回、NTFS 只读诊断及镜像演练、可逆的 Btrfs Swap 配置。各项的验证环境不同，详见 [PARITY.md](PARITY.md)。 | 系统级 Decky、主 EFI 整包重装或真实 NTFS 写入修复。 |
| 交付记录 | [`18b7187`](https://github.com/Zhucy123/SteamOS-Toolbox/commit/18b7187d7c3dab01834963d40e8096421a7cb209) 加入与包摘要、源码树绑定的本地 x86_64 验收表，区分通过、跳过、未测试。 | 把旧包的测试结果计入新包，或把验收表当作正式签名。 |

## 恢复时优先补齐

1. **旧版功能缺口。** 系统级 Decky 的安装、升级和插件运行仍未迁完；AnyDesk 新装和升级缺少可核验的官方包，ToDesk、AskLink 等厂商工具也尚未完成完整安装和卸载流程。不要把官网入口或暂存归档算作安装。
2. **系统写入和恢复。** 主 EFI 完整重装、真实 NTFS 修复和 Windows 休眠处理仍未覆盖；无生成器的 ZRAM 首次配置也未完成。先在隔离夹具验证拒绝条件、失败恢复和撤销，不在开发机或用户设备试写。
3. **统一验收与交付。** 完成功能后再统一打包，按 [TEST-PLAN.md](TEST-PLAN.md) 对对应归档测试，分别记录 Steam Deck、非 Deck SteamOS 和 ARM64。正式发布密钥与更新渠道仍未配置；隔离测试结果不能替代实机或正式签名。

开发验证继续用云电脑本地构建。候选工作流仅手动触发，但 `main` 仍有推送和 PR 自动触发规则；恢复后也不要为了试验直接开 PR、合并或触发 Actions，先复核会不会产生用量。
