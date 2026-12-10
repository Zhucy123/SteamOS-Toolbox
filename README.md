# SteamOS Toolbox

SteamOS 桌面模式下运行的 Rust + Slint 工具箱。**0.2.0-beta.6 是整合测试版，不是旧版的完整替代。** 原 Python 仓库不受影响。

## 启动

解压 Ubuntu 22.04 构建的 Linux x86_64 压缩包。在 Steam Deck 桌面模式双击 `steamdeck-toolbox`，或在解压目录的终端运行 `./steamdeck-toolbox`。无需安装 Python、Rust、GTK 或 VTE；图形版仍需系统提供兼容的窗口、字体和基础运行库。缺少 Flatpak 时，依赖它的软件管理与客户端启动不可用，其余功能仍可使用。

## 当前可用

- **系统和缓存**：系统、设备、内核、内存；识别主盘和已挂载 SD 卡 Steam 库，显示着色器与兼容数据占用。
- **Flatpak**：用户与系统清单分开；添加 Flathub、切换四种镜像或恢复官方源、从目录选多个应用或按 ID 安装、卸载、按范围更新。默认当前用户；系统范围可能需要系统授权。卸载不删除应用数据。
- **GE-Proton**：原生 Steam 最新版或指定标签；从官方 GitHub 下载、验证上游 SHA-512 并暂存解包，不覆盖已有版本。仅卸载由本工具安装的版本。暂不支持 Flatpak Steam 的 GE 安装。
- **着色器缓存**：退出 Steam 后可把某个 App ID 的缓存移出并恢复；已重新生成的缓存不会被覆盖。不触碰 Proton 前缀或存档。备份位于同一库的 `steamapps/.steamos-toolbox-shader-backups`，不会释放磁盘空间。
- **游戏平台与 Decky**：为当前用户安装或打开 Heroic（Epic）、Lutris（Ubisoft/Battle.net）；Decky 显示常见安装文件与插件元数据，提供上游指南，不负责提权安装。
- **高级检查**：UEFI、EFI 变量可见性、NTFS 挂载和 fstab 条目、Swap、ZRAM；可预览和导出 ZRAM 草稿。NTFS 可按 UUID 生成私有 fstab 备份、只读挂载候选和回滚副本。不执行系统写入、挂载或修盘。从已挂载标准 VFAT 路径只读识别 Clover，并备份和校验两个关键文件、演练恢复。
- **设置**：中英文、深浅色记忆。应用不以 root 运行。每项更改都要先预览再确认。

旧版功能的迁移状态见 [FEATURES.md](FEATURES.md)，完整替换验收项见 [PARITY.md](PARITY.md)。建议在备用 Steam Deck 或测试用户上按 [TEST-PLAN.md](TEST-PLAN.md) 验收。

## CLI

```sh
./steamdeck-toolbox --inspect system
./steamdeck-toolbox --inspect flatpak --en
./steamdeck-toolbox --inspect caches
./steamdeck-toolbox --inspect manage
./steamdeck-toolbox --inspect advanced
./steamdeck-toolbox --inspect gaming

# 默认只给出计划。加 --apply 才执行。
./steamdeck-toolbox --action install org.mozilla.firefox
./steamdeck-toolbox --action ge-install latest
./steamdeck-toolbox --action game-install epic
./steamdeck-toolbox --action flathub-mirror official
./steamdeck-toolbox --action zram-export balanced
./steamdeck-toolbox --action ntfs-draft 0123456789ABCDEF
./steamdeck-toolbox --action ntfs-rollback ntfs-EXAMPLE
./steamdeck-toolbox --action clover-backup /esp
./steamdeck-toolbox --action clover-rehearse clover-EXAMPLE
./steamdeck-toolbox --action shader-backup 'APPID@/absolute/path/to/steamapps'
```

Flatpak 操作可用 `--user` 或 `--system` 指定范围。GE-Proton 在下载及解包阶段可请求取消，只有到提交点才让 Steam 看到新目录。

ZRAM 草稿导出到当前用户的 `~/.steamos-toolbox-drafts`，不会覆盖同名文件，也不会写入 `/etc` 或启动/关闭 Swap。如不要草稿，删除该文件即可。格式沿用 [zram-generator 配置手册](https://github.com/systemd/zram-generator/blob/main/man/zram-generator.conf.md)。

NTFS 草稿使用 `lsblk` 只读识别分区（缺少时不影响其他功能），拒绝已挂载、重复 UUID 和已在 fstab 登记的目标。导出包含 fstab 私有副本，可能包含设备路径或挂载参数，不要公开分享。不会启动挂载或写入 `/etc`。参考 [Linux NTFS3 文档](https://docs.kernel.org/filesystems/ntfs3.html) 与 [systemd.mount](https://www.freedesktop.org/software/systemd/man/latest/systemd.mount.html)。

Clover 仅备份 `config.plist` 和 `CLOVERX64.efi`，只复制到私有用户目录。恢复演练在另一个目录重建并校验两个文件，不是完整 EFI 备份，不覆盖引导文件或改 EFI 启动顺序。参考 [Steam Deck Clover 上游项目](https://github.com/ryanrudolfoba/SteamDeck-Clover-dualboot)。

## 开发

Ubuntu 22.04 CI 使用 Rust stable 和 `libfontconfig1-dev` 构建，并以系统 XKB 和字体库验证 X11 启动；运行时不需要编译工具。项目保留木兰宽松许可证第 2 版；Slint 按随附的免版税桌面许可使用，About 页面有归属标识。

```sh
cargo fmt --check
cargo test --locked --no-default-features
cargo test --locked --release
cargo build --locked --release
```

参考：[Flatpak 命令文档](https://docs.flatpak.org/en/latest/flatpak-command-reference.html) · [GE-Proton 源项目](https://github.com/GloriousEggroll/proton-ge-custom)。
