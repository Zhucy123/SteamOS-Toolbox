# SteamOS Toolbox

面向 **SteamOS 桌面模式**的维护工具箱，采用 Rust 和 Slint 重写。Steam Deck 是其中一种设备，不是运行条件。通用功能按系统和本机能力提供；涉及具体硬件或固件的操作单独判断，不把某一机型的路径或参数套用到其他设备。

当前版本是 `0.2.0-beta.104`，用于集中验证，不是正式发布。只读检查、备份或演练不等同于实际安装和修复。旧版仓库独立保留。

标题栏可切换简体中文 / English，以及深色、浅色和 11 套扩展主题。主题和语言分别保存到当前用户的 XDG 配置目录；高对比大字主题会放大标题、说明和输出，不切换系统主题。

## 运行

1. x86_64 设备下载并解压 Linux x86_64 构建包。另有私有 ARM64 试用构建，功能范围和限制见[适用范围和验证状态](COMPATIBILITY.md)，还没有 Steam Frame 实机验收。
2. 在 SteamOS 上切换到桌面模式，以普通用户打开 `steamos-toolbox`。也可在解压目录运行 `./steamos-toolbox`。
3. 先看「系统信息」里的发行版、版本和设备，再进入相应功能页。旧入口 `steamdeck-toolbox` 在压缩包里保留为别名。

运行构建包不需要安装 Python、Rust、GTK 或 VTE；图形界面仍使用本机的窗口系统、字体和基础运行库。缺少 Flatpak 时只影响依赖 Flatpak 的操作。见[适用范围和验证状态](COMPATIBILITY.md)。

## 可以做什么

| 功能 | 当前支持 |
|---|---|
| Steam 游戏库 | 识别内置存储、已挂载移动存储和 Steam 配置中的库；按 App ID 备份、恢复或单独清理着色器与 Proton 前缀；不会自动删除存档 |
| Flatpak | 分用户和系统范围列出、安装、卸载和更新；切换镜像或恢复官方 Flathub，保留签名校验 |
| 兼容层 | 分开管理原生 Steam 和 Flatpak Steam 的 GE-Proton、CachyOS SLR 和 DW Proton；核对发行包，不覆盖已有版本 |
| 游戏与插件 | 安装或打开 Heroic/Lutris；有可用 Wine 时从官方安装 Ubisoft Connect、Epic Games、Battle.net 并分别管理独立前缀；查看 Decky 安装与插件，从官方稳定目录或可信本地 ZIP 管理普通插件 |
| 高级维护 | UEFI、NTFS、Swap 和 ZRAM 诊断；受条件限制的 Clover 备份与回退、NTFS 只读持久登记和下次开机内存设置；高风险写入须另行确认 |
| 界面 | 中英文、深浅色、偏好记忆 |

是否能使用某项功能，取决于本机实际安装、权限和硬件。已实现的引导和内存写入操作仍需按条件使用并做实机验收。本版支持在 Windows 端核对和修复数据卷的脚本导出，以及禁用状态下的 Decky 系统单元管理。SteamOS 直接修盘、清除休眠状态、系统级 Decky 自动启用、部分厂商软件和正式发布渠道仍未完成。参见[当前功能](FEATURES.md)和[完整替换清单](PARITY.md)。

## 高级操作的验证范围

**主 EFI 上的 Clover**。仅在备有独立恢复介质的可丢弃测试系统上使用。预览 `--action clover-primary-reinstall '/esp|GPT-PARTUUID|clover-vendor-ID|esp-files-ID'`，回退预览 `--action clover-primary-rollback '/esp|GPT-PARTUUID|clover-primary-ID'`。要求当前直接从目标分区首位 SteamOS 启动项启动、没有 BootNext、Secure Boot 已关闭。重装要求匹配完整分区文件备份、原有受支持的官方加载器及固定 5176 手动菜单候选。只交换 `EFI/CLOVER`，保留旧目录及回退记录，不改启动顺序。回退复核分区、两个目录和其余文件。交换失败时先核对两份目录和记录，避免直接重启。断电仍有损坏文件系统的风险。

**Windows 数据盘**。用 `--action ntfs-windows-recovery 'GPT-PARTUUID|NTFS-UUID'` 预览，确认导出时加 `--apply`。核对输出的 SHA-256 后在 Windows 审阅 `Check-DataVolume.ps1`。先恢复休眠的 Windows，备份数据，再用 Windows 管理员 PowerShell 运行。无参数时只核对唯一 GPT 数据分区和 NTFS 序列号。可单独用 `-Scan` 扫描。仅在关闭占用程序、确认可离线后才考虑 `-Repair`，还需输入完整序列号并确认 [Repair-Volume](https://learn.microsoft.com/en-us/powershell/module/storage/repair-volume?view=windowsserver2025-ps)。修复会使卷离线并写盘，无法由工具箱撤销。完成后完整关闭 Windows。SteamOS 不运行脚本、不写入目标分区、不删除休眠文件。

## 命令行

```sh
./steamos-toolbox --inspect system
./steamos-toolbox --inspect flatpak --en
./steamos-toolbox --inspect caches
./steamos-toolbox --inspect manage
./steamos-toolbox --inspect advanced
./steamos-toolbox --inspect gaming
./steamos-toolbox --inspect decky-store
./steamos-toolbox --inspect decky-user-retirement
./steamos-toolbox --action decky-user-park
./steamos-toolbox --action decky-user-restore

# 默认只预览；确认目标后加 --apply 才执行。
./steamos-toolbox --search-flathub Firefox --user
./steamos-toolbox --action online-install org.mozilla.firefox
./steamos-toolbox --action flatpak-shortcut org.mozilla.firefox
./steamos-toolbox --action install org.mozilla.firefox
./steamos-toolbox --action catalog-install 'com.tencent.WeChat,org.fcitx.Fcitx5'
./steamos-toolbox --action flathub-mirror official
./steamos-toolbox --action ge-install latest
./steamos-toolbox --action cachy-install latest
./steamos-toolbox --action dw-install latest
./steamos-toolbox --action ge-install-flatpak latest
./steamos-toolbox --action cachy-remove-flatpak cachyos-11.0-20261015-slr
./steamos-toolbox --action shader-backup 'APPID@/absolute/path/to/steamapps'
./steamos-toolbox --action shader-purge 'APPID@/absolute/path/to/steamapps'
./steamos-toolbox --action compat-backup 'APPID@/absolute/path/to/steamapps'
./steamos-toolbox --action compat-restore 'APPID@/absolute/path/to/steamapps'
./steamos-toolbox --action compat-purge 'APPID#DELETE-SAVES@/absolute/path/to/steamapps'
./steamos-toolbox --action zram-export balanced
./steamos-toolbox --action zram-pause zram0
./steamos-toolbox --inspect device
./steamos-toolbox --action deck-calibrate-sticks
./steamos-toolbox --action deck-calibrate-triggers
./steamos-toolbox --action hosts-steam-draft
./steamos-toolbox --action zram-resume zram0
./steamos-toolbox --action ntfs-mount-ro 0123456789ABCDEF
./steamos-toolbox --action ntfs-unmount 0123456789ABCDEF
./steamos-toolbox --action ntfs-check 0123456789ABCDEF
./steamos-toolbox --action ntfs-register-ro 0123456789ABCDEF
./steamos-toolbox --action ntfs-unregister 0123456789ABCDEF
./steamos-toolbox --action ntfs-draft 0123456789ABCDEF
./steamos-toolbox --action ntfs-rollback ntfs-EXAMPLE
./steamos-toolbox --action clover-backup /esp
./steamos-toolbox --action clover-rehearse clover-EXAMPLE
./clover-settings
./steamos-toolbox --action clover-settings-draft '/esp|10|SteamOS|classic'
./steamos-toolbox --action decky-plugin-install 'FOLDER@/absolute/plugin.zip#SHA256'
./steamos-toolbox --action decky-plugin-remove 'FOLDER'
./steamos-toolbox --action decky-store-install 'ID@VERSION#FOLDER'
./steamos-toolbox --action lsfg-native-install
./steamos-toolbox --action lsfg-flatpak-install
./steamos-toolbox --action lsfg-flatpak-remove 25.08
./steamos-toolbox --action decky-service-install
./steamos-toolbox --action decky-service-install-stopped
./steamos-toolbox --action decky-service-activate
./steamos-toolbox --action decky-service-remove
./steamos-toolbox --action ubisoft-install
./steamos-toolbox --action epic-install
./steamos-toolbox --action battlenet-install
./steamos-toolbox --action battlenet-remove
```

Flatpak 操作默认当前用户，可显式传 `--user` 或 `--system`。退回流程必须先确认目标和影响；应用不会以 root 身份启动。高级草稿放在 `~/.steamos-toolbox-drafts`，不改 `/etc`、活动 Swap、EFI 或 NVRAM。NTFS 私有备份可能包含机器的挂载参数，请勿公开分享。

应用页可以搜索内置软件库，按当前用户或系统范围隐藏已安装项，勾选多个应用后统一预览；也能按同一范围筛选并批量卸载已装应用。软件库安装先查询所选范围的 Flathub 稳定版清单，只在首选 ID 不存在时选择同一软件的其他 ID，每种软件只选一个。不会把 Chromium 当成 Chrome 的替代品，也不会在网络或安装失败后擅自改装。Fcitx 5 的中文附加包与主包一起核验并安装。CLI `install` 仍只使用明确指定的 ID，`catalog-install` 使用软件库规则。

联网搜索明确触发，按所选范围读取 Flathub 稳定版，搜索不会安装应用。结果行的预览只会安装所示的确切 ID。已装应用可另外预览并在当前用户的 XDG 桌面目录创建快捷方式，系统范围也只写当前用户的桌面。仅支持 HOME 下真实且存在的目录，不覆盖已有文件，不复制第三方启动命令。

Steam 缓存操作只在已识别、当前用户拥有的游戏库内执行，先退出 Steam 和游戏。备份是在同一文件系统移出目录，不立即释放空间。永久清理只允许已验证的工具箱备份，不会删除活动缓存或前缀；旧版无凭据的着色器备份可先恢复再备份。删除 Proton 备份可能永久丢失其中的本地存档、模组和设置，必须额外输入 `#DELETE-SAVES`，再确认执行。需要保留已生成的新前缀时，不要覆盖它；应用会拒绝恢复。

Decky 插件本地管理仅支持已有、当前用户可维护的标准安装。安装/更新需要可信上游 ZIP 与单独核对的 SHA-256；官方商店入口按 ID 和确切版本解析下载，只接受上游标准 CDN 和目录 SHA-256，不支持任意下载地址。可在原生 Steam 的 x86_64 SteamOS 安装或卸载单独的非 root Decky 用户服务；不覆盖既有官方服务，不支持 root 插件或 ZIP 之外的二进制。安装会为当前用户启用 Steam CEF 本地调试，需重启 Steam；卸载只撤销本工具箱创建且未被改动的标记，并保留插件与设置。用户服务暂不使用 Decky 内置更新器。退出 Decky 后才允许操作；更新与卸载都会保留插件目录备份，不删除设置。恢复可交换同一插件的两份版本；已有备份时不再覆盖，请先自行归档旧副本。

另有管理员助手命令 `decky-system install|update|rollback|remove|restore ACCOUNT`，默认只预览。只管理由工具箱创建的系统单元，限制为标准本地普通账号。安装时从标准输入读取 [Decky 官方发布](https://github.com/SteamDeckHomebrew/decky-loader/releases)的 x86_64 PluginLoader 3.3.0 或 3.3.1，升级仅允许从前者到后者，回退需要保留的旧版。应用时核对固定大小和 SHA-256。单元保持禁用，移除只归档单元，保留版本文件与用户数据。遇到活动服务、配置冲突或 systemd 尚未重新读取单元时会拒绝操作。该入口不重载服务、不设置 Steam CEF、不启用插件，也不支持以 root 身份运行插件。切勿以管理员身份直接运行用户可写目录中的程序。

远程工具支持当前用户的 [AnyDesk Flatpak](https://flathub.org/apps/com.anydesk.Anydesk) 和 KRDC。命令为 `--action anydesk-install`、`anydesk-update`、`anydesk-launch`、`anydesk-remove`，KRDC 使用 `krdc-` 前缀。安装与更新要求官方 Flathub 的 x86_64 稳定分支。启动时不传入连接目标。卸载保留设置和共享运行库。

旧工具箱安装的 AnyDesk 用户便携版，可在远程工具菜单确认后原样移出或恢复。先退出 AnyDesk；仅当原目录、旧桌面快捷方式和命令链接形状一致时才移出，不运行或删除程序文件，不覆盖其他安装。快捷方式与命令链接本身不修改，移出期间会暂时失效。Flatpak、系统包、个人设置不受影响。旧便携版由单独入口管理。远程工具也可单独暂存 AskLink 4.4.2.6 的 x86_64 官方程序和资源（由工具箱核对固定下载的 SHA-256，不是厂商签名）。暂存不使用包管理器或提权，不改系统、不创建服务或自启，不会打开应用。运行所需的音频和 X11 库及 SteamOS 兼容性尚待实机确认。若厂商下载在当前网络不可用，先从官方站点取得固定版本的 DEB，再用 `--action asklink-stage /绝对路径/AskLink-4.4.2.6-x86_64.deb --apply` 离线暂存；两条路径验证同一 SHA-256。

管理页按目录状态提供 AskLink 操作。发现目录只表示存在，请先退出应用，再选择校验、移出或恢复。命令行默认预览，加 `--apply` 执行。

```sh
./steamos-toolbox --inspect manage
./steamos-toolbox --action asklink-verify
./steamos-toolbox --action asklink-park
./steamos-toolbox --action asklink-restore
```

暂存后用 `--action asklink-install` 在默认的用户应用菜单登记入口。通过 `asklink-launch` 启动前会复核文件，直接点击桌面菜单会由系统启动应用。退出应用后用 `asklink-remove` 撤下原样菜单，再选择移出或 `asklink-purge`。后者永久删除经核验的程序文件，保留个人设置。以上命令默认预览，确认执行才加 `--apply`。不自动启动远程连接。

程序目录管理仅处理 `~/.local/share/steamos-toolbox/` 下的 `asklink-4.4.2.6` 与 `.asklink-4.4.2.6-parked`。校验对两种状态都有效。它逐项核对文件名、权限、归属、来源记录和三份程序资源的固定 SHA-256。链接、额外文件、改动或两处并存会阻止移动。移出后禁止重复暂存，恢复时不覆盖任何目标。移动保留全部文件，不释放空间，不停止后台进程，不接触应用的个人设置，也不代表应用已卸载。

没有系统 Wine 时，在「游戏与插件」选中厂商，再选「只下载 EXE（Bottles）」。确认后工具箱只保存厂商安装器与 SHA-256，显示完整文件路径，不启动安装器。可从软件库按用户安装 [Bottles Flatpak](https://flathub.org/apps/com.usebottles.bottles)，为每个平台新建一个独立容器，在容器内用「运行可执行文件」选择下载的 EXE。在文件选择器中可粘贴完整路径；不需要给 Flatpak 授权整个主目录。Bottles 自行管理兼容运行时和前缀，工具箱不会查看、覆盖或卸载这些容器。本流程不代表所有启动器已通过兼容性验收。

由工具箱直接安装和管理这三个 Windows 启动器时，需要可用的本机 Wine 与桌面会话，下载源分别来自 [Ubisoft](https://www.ubisoft.com/en-us/ubisoft-connect)、[Epic Games](https://store.epicgames.com/en-US/download) 和 [Battle.net](https://download.battle.net/en-us/desktop)。工具箱只接受已核对的 HTTPS 分发地址、重定向和 Windows EXE 格式，记录实际下载的 SHA-256，不当作厂商签名。独立前缀只隔离配置，不是进程沙盒。卸载会移出并保留整个前缀，已有备份时不会覆盖；恢复也不会覆盖活动前缀。它不会代为登录、安装游戏或导入旧版预制前缀。安装器在云端完成下载检查，未执行，Wine 兼容性需实机验收。

应用页的 Watt Toolkit 入口使用 [官方 Linux x86_64 Native AOT 包](https://github.com/BeyondDimension/SteamTools/releases/tag/3.4.0)。也可用 `--action watt-install /绝对路径/官方归档.tgz` 预览离线安装，仍校验同一官方摘要。安装只把校验通过的程序文件放进用户私有目录，不运行包内安装脚本，不自动启动。移出和恢复只处理工具箱自己的安装，不覆盖其他版本，不删除设置。打开客户端需当前桌面会话；客户端不是沙盒，工具箱不会替你开代理或安装证书。

**旧版 Watt Toolkit 证书清理**

`--inspect watt-legacy-anchor` 只读报告旧版固定的本地 PEM 与 SteamOS 系统锚点文件的**原始字节 SHA-256**。这不是证书 DER 指纹，也不能证明证书来源或当前信任状态。若你已经独立确认要撤下的确切旧文件，可预览 `steamos-toolbox-admin watt-legacy-anchor park FILE_SHA256`，再由管理员加 `--apply`。只会把固定锚点原样移到同一文件系统、信任来源目录以外的私有归档，不覆盖同名文件，不动 hosts 或其他证书，不会增加信任。

归档**不等于立即取消系统信任**：旧安装留下的 p11-kit 副本、已经生成的 CA 包以及浏览器独立证书库可能仍然信任该证书，请用相应系统工具单独核验；[Arch 的信任库文档](https://man.archlinux.org/man/update-ca-trust.8)说明了来源目录和生成包的区别。可记录盘点同时输出的证书 DER SHA-256，用 `--check-watt-legacy-trust DER_SHA256` 只读核对 SteamOS 已生成的 TLS PEM 包。0 条匹配仅代表在该文件中未发现，不代表完全取消信任；文件缺失或格式无效会报告未知。工具箱不会自动重建信任包或重装该证书。

ZRAM 会话操作只针对由系统生成、未改动的相应交换单元，不创建交换区、不改启动配置。暂停要求该设备完全未使用，且可用内存不少于 512 MiB 或总内存的 10%（取较高者）。权限不足会直接拒绝，避免在检查后等待授权而使判断过时。恢复仅接受本次会话由工具箱暂停的同一单元。系统或内存状态变化时不会自动重试。

发行包另带独立的 `steamos-toolbox-admin`。运行 `./steamos-toolbox-admin zram set conservative` 或 `zram set balanced` 可普通用户预览。只有在管理员明确以已核验的管理员程序添加 `--apply` 时，才会为已有的 zram-generator 管理的 `zram0` 安装固定配置；大小上限分别取半数物理内存与 2 GiB 或 4 GiB 的较小值。不覆盖第三方配置，不改压缩算法或交换优先级，不重载、不停止交换、不自动重启。管理员用同一程序的 `zram rollback --apply` 将本工具未改动的选项移出；`zram restore --apply` 恢复该副本。有竞争配置或外部修改就拒绝。请勿以管理员身份启动桌面程序。

磁盘 Swap 文件分两步：`steamos-toolbox-admin swap prepare 1g`（或 `2g`）和 `steamos-toolbox-admin swap arm`，均先预览，实际执行需管理员身份及 `--apply`。仅支持已可写的 ext4：完整写入分配空间并核验交换文件标记，至少保留 1 GiB 或 5% 文件系统空间，取较大值。第二步才登记单独的 systemd 交换单元，供下次启动使用，不改 fstab，不立即启用或重启。`swap rollback --apply` 仅移除工具箱的启动登记，保留数据和同一次启动已启用的交换区；之后仍可登记。普通 prepare 不接受 Btrfs，不会自动更改卷设置。不要把 Swap 文件复制或共享，内容可能含有内存数据。

专用 Btrfs：`steamos-toolbox-admin swap prepare-btrfs 1g`（或 `2g`）需要预先把单设备、空的 Btrfs 顶层卷单独挂载到 `/var/lib/steamos_toolbox`（挂载根目录需由 root 拥有且权限为 0700）。需要系统自带 btrfs-progs 6.1 或更新版本。工具不分区、不格式化、不挂载；使用官方换页文件创建和映射检查，保留空间，之后仍要单独使用 `swap arm`，启动机器前应确保该卷能持久挂载。不要把交换文件直接写入共享系统子卷或有其他数据的子卷；活跃交换文件会影响 Btrfs 的 scrub、balance 和快照。工具不启用休眠，也不会在当前会话启用交换。

已由管理员明确挂载单设备 Btrfs 顶层（ID 5）到固定路径 `/var/lib/steamos_toolbox_btrfs_top` 时，可用 `steamos-toolbox-admin swap init-btrfs-subvolume BTRFS_UUID` 预览。加 `--apply` 后仅建立私有空子卷并输出供复核的挂载条目，不修改 fstab、挂载或激活 Swap。没有覆盖同名目录或子卷的模式。

共享 Btrfs 卷可单独使用已存在的顶层 `/@steamos-toolbox-swap` 子卷。管理员首次把该子卷挂到 `/var/lib/steamos_toolbox`（root、0700）后，可预览并显式运行 `swap register-btrfs-mount BTRFS_UUID --apply`，写入绑定文件系统 UUID 与子卷数字 ID 的固定 systemd 挂载单元，不独立启用、不修改 fstab；也可以继续使用唯一且匹配的 fstab 条目。然后使用 `swap prepare-btrfs-subvolume 1g` 和单独的开机登记。撤销时先用 `swap rollback --apply` 撤销下次启动 Swap，再用 `swap rollback-btrfs-mount BTRFS_UUID --apply` 在同一子卷仍明确挂载时仅移除未修改的挂载单元，不卸载当前挂载或删除文件。程序拒绝快照、接收子卷、挂错路径、多设备和重叠配置；准备阶段不创建或删除子卷，不修改 fstab，不启动当前 Swap。之后单独核验并登记下次启动，也可撤销登记。不要把独立 Swap 子卷纳入快照。


### 桌面入口与旧版迁移

如果希望双击启动新版，先把二进制放在固定位置，然后在「应用与 GE-Proton」页添加桌面快捷方式，或使用 `--action toolbox-desktop-shortcut --apply`。只写当前用户的 XDG 桌面，不覆盖任何图标。

旧版 v2.2.3 的 [安装脚本](https://github.com/Zhucy123/steamdeck_toolbox/blob/2bc3e2d20f17ad4603fdf8f309124cd237a64639/install_gui.sh) 把图标固定放在 `~/Desktop/Deck工具箱.desktop`。`--legacy-desktop park` 只核对这条旧入口；加 `--apply` 才移动到同目录的隐藏备份。`--legacy-desktop restore --apply` 可以原样恢复，遇到已有文件就拒绝。只接受准确的旧模板（系统 Python 路径、当前 HOME），不运行、读取或删除旧 Python 脚本，不碰新版图标；两个动作彼此独立。

### 离线安装 Proton 兼容工具

如果 SteamOS 设备无法联网，在另一台设备从发行页获取支持的 x86-64 包：[GE-Proton 11-17](https://github.com/GloriousEggroll/proton-ge-custom/releases/tag/GE-Proton11-17)、[CachyOS Proton SLR 11.0](https://github.com/CachyOS/proton-cachyos/releases/tag/cachyos-11.0-20261015-slr) 或 [DW Proton 11.0-18](https://github.com/dawn-winery/dwproton-mirror/releases/tag/dwproton-11.0-18)。工具箱只接受这三份稳定包与发行记录完全一致的大小和 SHA-256，不接受自行提供的哈希、`latest` 或其他版本。

把包复制到设备后，预览 `./steamos-toolbox --action proton-offline 'GE-Proton11-17|/绝对路径/GE-Proton11-17-x86_64.tar.gz'`。若使用 Flatpak Steam，改为 `proton-offline-flatpak`。确认后加 `--apply`。没有联网请求，不执行包内程序，不覆盖已有版本。退出 Steam 后再安装，并预留原压缩包大小及解压空间；完成后重启所选 Steam 客户端。

### 第三方工具：官方支持入口

在「应用」页选择厂商官方支持或下载页，预览将打开的网址和已知限制，确认后才交给默认浏览器。命令行同样可用，例如 `./steamos-toolbox --action vendor-guide anydesk`；确认打开时加 `--apply`。工具箱不下载安装、不发起远程会话，也不修改系统。厂商说支持 Linux、Arch 或 Steam Deck，不代表所有 SteamOS 设备都能使用。

| 工具 | 官方页面与已知范围 |
|---|---|
| AnyDesk | [平台支持](https://support.anydesk.com/supported-operating-systems)未列出 SteamOS；Wayland 只能主动连出，接受连入需要 Xorg。 |
| ToDesk | [Linux 下载说明](https://docs.todesk.com/linux.html)包含 Arch 选项和系统服务说明，未验证 SteamOS 安装。 |
| AskLink | [个人版下载](https://www.asklink.com/download/personal)列出 Linux；SteamOS 安装、被控、卸载未验证。 |
| 网易 UU | [主机加速官网](https://uu.163.com/console/)；未验证掌机本地安装包或非 Deck 设备。 |
| 迅游 | [官方下载](https://www.xunyou.com/download.shtml)；未验证旧 Steam Deck 插件仍受支持。 |
| 奇游联机宝 | [主机支持说明](https://www.qiyou.cn/main/ljb-overview)列出 Steam Deck 插件及外部路由器、加速盒方案，未验证本地安装。 |
| ToMoon | [上游项目](https://github.com/YukiCoco/ToMoon)；未验证运行权限、网络改动和回退，不由工具箱安装或更新。 |

### 保留旧版 Clover 菜单偏好

如果已有工具箱校验过的 `clover-BACKUP`，可预览 `--action clover-upstream-migrate '/绝对路径/CloverV2-5176.zip|clover-BACKUP'`。确认后加 `--apply` 只在私有目录生成候选：迁移官方归档里确实存在的主题，以及可识别的静态默认卷高亮。自动启动持续关闭；不复制旧倒计时、引导文件路径、驱动、自定义启动项或来路不明的主题。不认得的配置会拒绝。候选仍须走既有次要 EFI 替换和校验、回退流程；此命令本身不写 EFI 或 NVRAM。

默认不迁移显示模式。若已确认目标固件支持原显示模式，可选「迁移菜单和分辨率」或 `--action clover-upstream-migrate-display '/绝对路径/CloverV2-5176.zip|clover-BACKUP'`。此项额外读取备份中 `GUI/ScreenResolution`，必须是旧版使用的 `1280x800`、`1920x1080`、`1920x1200` 或 `2560x1600`。工具箱不按设备型号猜测固件支持情况。只改已有配置的显示模式时可在独立配置页选取，或预览 `--action clover-settings-draft 'clover-BACKUP|-|-|-|1920x1200'`。第五项省略或填 `-` 时保留原值。生成草稿不会改引导分区。

### NTFS 镜像引导扇区演练

如果有已知非休眠、可丢弃的 NTFS 分区镜像，可以预览 `./steamos-toolbox --action ntfs-image-boot-rehearse 'NTFS-UUID|/绝对路径/image.img'`。必须提供该分区的真实十六进制 UUID。确认后加 `--apply`，仅当 512 字节主扇区的结尾恰好清零、其他字节与完整备份扇区一致且两份卷标志均为零时，才在私有目录生成只修改这两个字节的新镜像和 SHA-512 记录。仅支持不超过 2 GiB 的分区普通文件，不接受整盘或块设备，不会改源文件或挂载。工具不会确认 Windows 是否休眠、不能修复文件或替代 chkdsk，也不能用来判断是否能安全写入磁盘。镜像含有分区内的数据，不要分享。

在「高级检查」可查看 NTFS 的两个标识。对匹配且未挂载的 GPT Microsoft Basic Data NTFS 分区，可用「备份引导扇区」或 `--action ntfs-boot-capture 'GPT-PARTUUID|NTFS-UUID'` 预检；明确执行后，UDisks 可能要求授权。只读打开后只保存分区首尾各 512 字节及其 SHA-256 收据到本人私有目录，不读目录或用户文件，不修改分区。首尾几何和标识必须一致，或有一份完整、一份属于受支持的清零形态。它不是磁盘镜像，不修复卷、不判断 Windows 休眠、也不证明可安全写入。

如果清零的是分区镜像最后一个 512 字节扇区的引导签名，而主引导扇区完整，则改用 `--action ntfs-image-backup-boot-rehearse 'NTFS-UUID|/绝对路径/image.img'`。只当两个扇区其余 510 字节相同、分区边界和 UUID 均吻合、两份卷状态为零时，才允许加 `--apply` 在私有副本恢复最后两字节。两个签名都缺失、选错扇区或其他内容不同都会拒绝。它仍不能判断休眠或修复实际分区。
如果是单个完整扇区（512 字节）全部清零，可改用 `ntfs-image-zeroed-primary-rehearse` 或 `ntfs-image-zeroed-backup-rehearse`。用相同的 UUID 和镜像参数预览，加 `--apply` 才会从完好的另一份扇区重建私有副本。两份卷记录必须独立验证且均无异常标志；部分覆盖、两个扇区均损坏、UUID 或边界不匹配一律拒绝。新副本附带改写范围以及源、输出的 SHA-512；不写原文件、不写真实磁盘，也不判断休眠。


### 恢复缺失的 Clover 目录

如果当前 EFI 分区仍有其他有效引导目录，但 `EFI/CLOVER` 已丢失，可以用自己的 `clover-…` 文件备份恢复。先用 `--action clover-esp-backup /esp --apply` 保存当前分区内容，再预览 `--action clover-restore-missing '/esp|clover-ID|esp-files-ID'`。用实际挂载点和两个备份 ID 替换示例。确认选对分区后才加 `--apply`。目标必须是已可写、有明确 GPT 和 FAT 标识的 EFI 分区，安全启动处于关闭，且当前分区匹配刚备份的文件树。只接受带已核验官方 5175 或 5176 引导器的本机可信备份；目录里的其他自定义驱动和配置按备份校验，不是官方认证。已有目录（包括空目录）不会被覆盖。操作不修改其他引导目录、NVRAM 或启动顺序，也不写入原始磁盘镜像。保留两份备份。此次恢复会给出 `clover-restore-ID`，可在同一次启动和同一挂载中预览 `--action clover-restore-park '/esp|clover-restore-ID'`，再按需加 `--apply`。只有能识别且文件完全未改动的恢复副本才会被移到同一分区的 `EFI/.clover-restore-ID-parked`；不删除文件，也不修改启动项。此操作会暂时使 Clover 无法从原路径启动，有其他可用引导方式时才执行。不建议拿正在使用的 EFI 分区做试验。

### 替换次要 EFI 分区上的完整 Clover 目录

已安装 Clover 时，可用自己的完整 `clover-ID` 备份替换，也可使用下文从官方 ZIP 生成的固定候选。先备份当前分区，再用 `--action clover-tree-replace '/esp|clover-ID|esp-files-ID'` 预览。只允许已可写的次要 EFI 分区；当前必须通过另一 GPT 分区上的 SteamOS 启动项引导，该项要在 BootOrder 首位且不得有 BootNext，替换时安全启动需关闭。源和目标的加载器必须属于已核验的官方版本，其他自定义文件仅按备份校验。

确认后加 `--apply`，工具先写私有恢复记录，再保留旧目录并放置新目录，不改固件。FAT 上是两次移动而非一次原子替换。若程序在同次启动、同一挂载中被中断，或想恢复未改动的替换，用 `--action clover-tree-rollback '/esp|clover-tree-ID'` 预览并确认。旧目录和经过核验的替换目录都不删除。操作中断后不要重启，应先核对路径并恢复；断电、重启或重新挂载后不会自动恢复。请仅在有另一条有效启动路径的测试环境先验，不用于当前启动分区。

若已经重启或重新挂载，可用新版替换操作生成的记录，预览 `--action clover-tree-recover '/efi|clover-tree-ID'`；以实际标准挂载点替换 `/efi`，确认后加 `--apply`。只在仍能从另一 GPT 分区直接启动 SteamOS 且无 BootNext 时尝试；当前 GPT PARTUUID、FAT 卷标识、所有无关文件及保留的旧目录必须匹配记录，当前替换树或已移出的替换树也必须完整。缺旧记录、文件被修改或形态不明会拒绝，不修改其他引导目录、固件或原始扇区。自动化测试使用隔离镜像的两个挂载点；真实重启仍待实机验收。

### 从旧版导入界面偏好

首次运行新版前，可用 `steamos-toolbox --import-legacy-preferences` 预览，再加 `--apply` 导入旧版默认位置的语言和主题。原 JSON 不改；已有新版偏好（包括 XDG 下的设置）则不覆盖。不导入插件、凭据或其他配置。旧版「跟随系统」语言在新版仍保持跟随，并按启动时的 locale 在中英之间选择；旧版历史遗留的「跟随系统」主题按旧版规则回退为深色。导入后启动新版即可看到设置。

### 连接远程桌面：KDE KRDC

用 [KDE KRDC](https://apps.kde.org/krdc/) 可以从 SteamOS 桌面连接已有的 RDP 或 VNC 服务。在工具箱的 **安装 KRDC 客户端** 预览并确认，或运行 `--action krdc-install --apply`，从[官方 Flathub 条目](https://flathub.org/apps/org.kde.krdc)为当前用户安装 x86-64 稳定版。可能一并下载 KDE 运行库。工具箱要求使用官方 Flathub 地址并开启 GPG 校验；如使用了镜像源，可先显式切回官方源。之后用 **打开 KRDC 客户端**（`--action krdc-launch --apply`），在 KRDC 中自行选择有权连接的机器。用 `--action krdc-remove --apply` 卸载该应用，保留书签、设置和运行库。

这是向外连接的客户端，不是 AnyDesk/ToDesk 的中继或被控端替代品；不会让别人控制这台 SteamOS 设备。工具箱不会传入主机、凭据或连接文件，不会安装远控服务、改防火墙或绕过认证。SteamOS 的 Wayland/X11 实际连线仍需设备验收。

### CryoByte 风格内存参数

`steamos-toolbox-admin cryo-memory stage --print-config` 列出旧版方案的五个 VM 参数。若确定要使用，管理员可执行 `cryo-memory stage --apply`，只为下次启动新增一个可撤销的配置文件，不加载参数、不停用 ZRAM、不替换活动交换区。检测到较晚生效的本地覆盖或以字节指定的脏页阈值会拒绝；`cryo-memory rollback --apply` 只删除未被编辑的工具箱文件。较高的脏页比例会让待写磁盘数据停留更久，不能当作每台机器的默认推荐。需要旧方案的 16 GiB 容量时，`swap prepare 16g` 或独立卷上的 `swap prepare-btrfs 16g` 分开预览、应用、登记，仍不替换原有交换区。



要一次撤销本工具箱写入的下次启动内存设置，先运行 `steamos-toolbox-admin memory reset-next-boot` 检查，确认后才以管理员运行 `steamos-toolbox-admin memory reset-next-boot --apply`。它先核验三项，再移除本工具箱的磁盘 Swap 启动链接、留存原样 ZRAM 配置、移除未被编辑的固定 Cryo 参数。不删除 Swap 文件、单元或外部配置，不停用正在使用的 Swap，也不改内核值、重载服务或触发重启。发现陌生内容或不明备份时整组在开始前拒绝；写入阶段各项分别核验，若中途出错会报告已完成部分并停下，修正后可再运行。这不是旧版对所有活动交换区的强制清理。

NTFS 会话挂载用系统 UDisks2 与桌面授权，不需要 sudo。工具箱只允许按唯一 UUID 挂载未配置、未挂载的分区，使用只读、不恢复、禁执行的参数；不支持这些参数时不会改用较宽松的挂载。卸载前复核当前会话记录以及挂载 ID，不接管已有或后来替换的挂载，不强制卸载。只读一致性检查由 UDisks 执行，不等同于 Windows chkdsk 或修复。持久挂载另有明确授权入口：UDisks2 将单个带标记的只读按需挂载条目写入 fstab，事先保留私有备份，不会立即挂载或自动重启。撤销只移除原样条目，不覆盖整份配置；完成后由用户择时重启。草稿命令仍然只生成副本。

Windows 专用图形入口只在挂载的 EFI 分区有可识别 Windows 引导文件，或 UEFI 启动顺序有指向该文件的活动条目时显示。仅发现 NTFS 不算双系统。固件条目可能过期，检测也不证明 Windows 能启动。诊断仍可读取；不会自动挂载未访问的 EFI 分区。可直接运行包内 `clover-settings`，或运行 `steamos-toolbox --clover-settings` 打开独立配置页；单击独立页的「添加桌面快捷方式」并确认，可在当前用户的 XDG 桌面创建入口；也可用 `--action clover-settings-shortcut --apply`。只指向当前运行的工具箱程序，建议先把程序放在固定位置；已有同名文件不覆盖。创建快捷方式不需要 EFI 已挂载，不影响引导。图形页可导出带原始备份的超时、默认卷、主题和分辨率草稿。检测到已可写的 EFI 时，独立页会列出可选挂载点，并提供应用与撤销的预览。必须明确选择挂载点并确认，未确认不写 EFI。

图形页和 `--inspect clover` 只读列出 UEFI 当前启动项、一次性启动项和固件顺序。可解析的条目显示启用状态、实际引导文件分类及 GPT 分区 ID（如有）。标签不参与判断；此列表不测试能否启动，也不修改固件。

`steamos-toolbox --clover-order-plan /esp` 可只读生成顺序调整预览。它要求选择已挂载的标准 GPT EFI 分区、分区里有与上游 5176 完全一致的 Clover 文件，并且固件顺序里有唯一已启用、分区 ID 相同的 Clover 项。输出原顺序及仅将该项移到第一的建议；不改变一次性启动项，也没有应用选项。

单独的管理员入口 `steamos-toolbox-admin clover-order first /esp` 默认显示说明；仅当 Secure Boot 已明确关闭，并通过上述核验时，显式附加 `--apply` 才尝试改动现有 `BootOrder`。工具先写入仅管理员可读的恢复记录，回读确认，不改 `BootNext`、各启动项内容、EFI 文件或 Secure Boot。需要恢复时，在同一次系统启动中运行 `steamos-toolbox-admin clover-order rollback --apply`；若其他工具改过固件顺序或启动项，恢复中止。请先备份，避免与其他引导工具同时运行；功能仍需真实固件环境验收，不会为你重启。


Clover 备份从已挂载的标准 VFAT 路径只读复制整个 Clover 目录，保留驱动、主题及子目录，逐文件校验 SHA-512。恢复演练输出到用户私有目录；兼容旧版两个关键文件的备份。同一目录最多 4096 项，最多 256 MiB。不会复制其他引导程序或写入 EFI、固件启动顺序。

仅在 EFI 已经由当前普通用户可写时，可用命令行预览 `steamos-toolbox --action clover-settings-apply '/esp|clover-settings-实际草稿名'`。确认后加 `--apply`，只替换原内容仍匹配的 `config.plist`；不会提权、重挂载或改 NVRAM。撤销用 `clover-settings-rollback`，同样先预览，再加 `--apply`。只接受本次启动的同一挂载点且配置仍是本次草稿。请保留私有原件；断电或重启后不承诺自动回滚。

设备页按硬件启用校准：仅在运行 SteamOS 的 Steam Deck 上，通过 Konsole 打开系统已安装的摇杆或扳机校准程序。工具箱不代为完成校准，也不修改其他设备的控制器。Hosts 清理草稿仅删除旧版明确列出的 Steam 域名，保留同一行的其他别名、localhost 与注释。私有目录内保留原件、候选和 SHA-512 记录；不会替换系统 hosts，不是 DNS 缓存刷新。

原生 Steam 兼容层支持 GE-Proton、[CachyOS Proton SLR](https://github.com/CachyOS/proton-cachyos/releases) 和 [DW Proton 的发布方镜像](https://github.com/dawn-winery/dwproton-mirror/releases) 的稳定 x86_64 版本。CachyOS 不自动使用 v3/v4 或 nightly；DW 下载自其项目链接的 GitHub 发布镜像，不使用第三方代理或种子。先对照发布元数据的摘要再解包，安装不覆盖现有版本，卸载只针对工具箱有记录的同版本。窗口里显式选原生或 Flatpak Steam；CLI 默认原生，加 `-flatpak` 后缀才使用 Flatpak Steam。Flatpak 需已安装 `com.valvesoftware.Steam` 并至少启动一次以初始化用户目录；不会向另一个范围回退。工具箱管理的是各客户端用户目录内的兼容层，不卸载 Flathub 的 Proton 扩展或 Steam 自带版本。

当前用户安装的 Flatpak Steam 可以添加 [Flathub 的 LSFG-VK 扩展](https://github.com/flathub/org.freedesktop.Platform.VulkanLayer.lsfgvk)。工具箱读 Steam 运行时，匹配 24.08 或 25.08 的签名扩展；不接管已装版本，撤销前核对分支、来源和提交。需要已有 Lossless Scaling，按 [LSFG-VK 上游指南](https://lsfg-vk.dev/docs/installation/) 自行配置；不会自动启用游戏参数、购买软件或安装 Decky 插件。此操作不是原生 Steam Vulkan 层安装。

原生 Steam 路线会把官方 LSFG-VK 2.0.0 的原样动态库和清单放到工具箱私有目录，而非用户全局 Vulkan 搜索路径。安装后也不会自动加载。已有合法 Lossless Scaling 的用户可按发行方说明手动选择游戏，并为单个游戏设置 Vulkan 加载器的 `VK_ADD_IMPLICIT_LAYER_PATH` 指向命令输出的私有清单目录。此功能不安装 Decky 插件，不下载或修改 Lossless Scaling 的游戏文件。真实游戏兼容性待实机验证。

发布包内置经授权的 Noto Sans SC 界面字形子集，不依赖系统字体来显示内置中文按钮和说明；路径中的额外字形仍取决于系统字体。许可证见 `licenses/OFL-Toolbox-UI-SC.txt`。

在 Proton 卸载页可用完整目录名移出或恢复外部安装的 GE-Proton、CachyOS SLR 和 DW Proton。先退出 Steam 和游戏；操作只把兼容层目录移到同一 Steam 根目录下的私有停放区，不删除、不覆盖、不改游戏前缀或启动参数。已移出版本可在管理报告中查到。CLI 对应 `--action proton-external-park 名称` 或 `--action proton-external-restore 名称`，Flatpak Steam 用相应的 `-flatpak` 后缀。默认预览，不验证外部文件来自何处，也不运行它们。

## 开发与验证

主分支的 `.github/workflows/check.yml` 仅声明 `workflow_dispatch`，保留原有七项作业和此前仅在推送时运行的测试。运行托管作业会消耗额度。日常开发在普通 Linux x86_64 测试账号使用 `bash ci/local-batch.sh`，它不调用 GitHub，不需要管理员权限。

本地批量脚本检查格式、命令行和 Slint 发布测试、临时打包、Decky 用户数据夹具和签名更新（临时密钥与本机 HTTPS）。需要 Rust、Python 3、OpenSSL、可用的系统 TrueType 字体和本机回环网络。已缓存依赖时可设 `CARGO_NET_OFFLINE=true`。安装 dosfstools、ntfs-3g 和 blkid 可追加普通镜像测试。提供干净的 X11 测试显示和 xwininfo 可检查两种窗口。可设 `TOOLBOX_ASKLINK_PACKAGE` 和 `TOOLBOX_CLOVER_ZIP` 指向上述官方原包，增加离线验证。可设 `TOOLBOX_ZRAM_GENERATOR` 指向可信发行版的生成器可执行文件，以临时根目录检查首配和撤回。设置 `TOOLBOX_DECKY_FIXTURES` 指向含 `loader-3.3.0` 和 `loader-3.3.1` 的目录可检查系统单元的离线操作。装有 pwsh 时运行 Windows 存储模拟测试。隔离环境可设 `TOOLBOX_VIRTUAL_KWIN=1`，用独立的 D-Bus 和虚拟 KWin 检查两个 Wayland 窗口的标题、缓冲区提交及回调。检查日志和交接表中的跳过项。该脚本不挂载镜像，不运行厂商程序，不覆盖容器、虚拟机、ARM64 或 SteamOS 实机验收。

Ubuntu 22.04 CI 构建 Linux x86_64 包，执行 Rust 测试，并在核验 SHA-256 后解包启动主界面和独立 Clover 界面。另设干净 Ubuntu 运行容器以普通用户、断网验证 X11 与原生 Wayland，保存中英文 X11 截图及协议日志；只有对应 CI 成功才算通过，截图仍需目视核验。它不能代表所有 SteamOS 设备均已实测。新增模块按[兼容性规则](COMPATIBILITY.md)和[跨设备验收清单](TEST-PLAN.md)验证。

```sh
cargo fmt --check
cargo test --locked --no-default-features
cargo test --locked --release
cargo build --locked --release
```

项目使用木兰宽松许可证第 2 版；Slint 按随附的免版税桌面许可使用，归属信息可在应用的关于页查看。

### Steam Hosts 清理（可撤销）

先用普通工具导出草稿，或运行 `steamos-toolbox-admin hosts clean` 看操作计划。只有显式以管理员身份执行 `steamos-toolbox-admin hosts clean --apply` 才会改动 `/etc/hosts`。只移除旧工具指定的 Steam 别名；不添加映射、保留其他别名和注释、不清 DNS 缓存。

`steamos-toolbox-admin hosts rollback --apply` 只在当前文件仍与工具保存的结果完全相同时，才还原原文件。事务文件仅管理员可读，保留一组原始/清理状态；不吸收之后的外部编辑，也不处理链接、容器绑定的 hosts、含扩展属性的文件或只读文件系统。

### 初次配置 ZRAM

系统已有发行版提供的 zram-generator、且没有其他 ZRAM 配置或已初始化设备时（内核预建但初始化状态和容量均为零的单个 zram0 不算已使用），可用 `steamos-toolbox-admin zram bootstrap conservative|balanced` 查看计划。只在手动以管理员身份传入 `--apply` 时写入用于未来启动的配置：分别以 2 GiB 或 4 GiB 为上限，且不超过总内存的一半。不安装系统包、不加载模块、不改变当前交换空间。已有 ZRAM 的系统仍用 `zram set`；如遇其他生成器配置、服务、掩码或内核参数则拒绝。

优先使用发行版的 [zram-generator](https://github.com/systemd/zram-generator) 与配套单元。若两者均缺失、无冲突配置或活动设备，可预览管理员助手的 `zram install-generator`。此离线选项限 x86_64 SteamOS、glibc 2.39 及以上。执行时标准输入只接受从已验证签名的 [Arch 1.2.1-1 归档](https://archive.archlinux.org/packages/z/zram-generator/zram-generator-1.2.1-1-x86_64.pkg.tar.zst) 提取的 `usr/lib/systemd/system-generators/zram-generator`，SHA-256 为 `ec52309aa99a2cf7f428a1ee8d043d49ab50009a9a30c1ff52d25cd25c3dd316`。只在 `/etc/systemd` 下安装生成器及固定服务单元。配置需另行执行 `zram bootstrap`。撤销配置并确认无活动设备后，才可用 `zram remove-generator` 移除工具箱组件。系统更新后若发行版新增组件，请先核对重叠配置。

### 检查 NTFS 卷状态

在“高级”的 Windows 互通区选择“检查 NTFS 状态”，或用 `steamos-toolbox --action ntfs-flags <16位UUID> --apply` 检查选定的未挂载分区。系统可能要求授权；工具只获取只读盘描述符，核对卷序号、分区末尾的备用引导扇区和两份卷记录后报告脏标志，不挂载、不修复、不写入分区，也不需要额外安装 ntfs-3g。当前只验证 512 字节逻辑扇区的 NTFS 3.1；遇到分区边界不匹配、备用引导扇区损坏或主/备信息不一致时，不给出判断。脏标志未设置并不代表 Windows 未休眠或可安全写入。若报告不一致或脏标志，先备份可读数据，再回到 Windows 确认正确卷后按 [Microsoft 的 CHKDSK 说明](https://learn.microsoft.com/windows-server/administration/windows-commands/chkdsk) 检查；本工具不执行或模拟 Windows 修复。

在工具箱本次会话已为该 UUID 临时只读挂载后，可选择“检查休眠标记”，或运行 `steamos-toolbox --action ntfs-hibernation <16位UUID>` 查看预览，再加 `--apply` 执行只读检查。它只读取同一已验证挂载根下 `hiberfil.sys` 的前四个字节，报告已识别的 `hibr` / `HIBR`。没有标记或未识别不等于可写；不检查或清除其他休眠数据、不修复，仍应先在 Windows 正常完全关机。


### EFI 分区文件备份和恢复演练

- `steamos-toolbox --action clover-esp-backup /esp --apply` 读取已挂载的 VFAT 根目录，将各厂商引导文件、其他文件和空目录备份到私有 `esp-files-…` 目录，并生成逐文件 SHA-512 清单。
- `--action clover-esp-rehearse esp-files-备份编号 --apply` 校验后，把文件重建到新的私有 `esp-rehearsal-…/ESP` 目录。
- `--action clover-esp-verify '/efi|esp-files-备份编号' --apply` 只读确认挂载目标的文件、目录及字节与备份一致，不接受额外文件。图形界面也支持这三个操作。

这是文件级备份，限制 4096 项、单文件 64 MiB、总量 256 MiB；超限、无法读取或校验不一致时不生成部分备份。不包含分区表、扇区、卷 ID、时间戳或 UEFI 启动变量，不会把文件写回 EFI，也不保证可引导。

### Decky 服务诊断

`./steamos-toolbox --inspect decky-services` 只读检查系统和当前用户的 `plugin_loader.service`，以及工具箱自己的用户服务。报告加载、运行、启用、服务定义所在层、覆盖与待重载状态；管理器不可访问时不会误报为未安装。服务名称或定义位置不能证明加载器来自官方。诊断不会启动、停止或迁移服务。

升级或迁移前，可以先用 `--decky-state-backup --apply` 备份当前用户 `~/homebrew/settings` 与 `~/homebrew/data`，再用 `--decky-state-rehearse decky-state-ID --apply` 核验并复制到另一个私有目录。建议先退出 Decky，避免配置在复制时变化。工具箱不复制服务、插件目录和日志，不改现有数据、不改变权限、不接管 root 程序。若旧安装的目录归 root 所有或包含不安全条目，备份会停止；不要用 sudo 运行桌面程序。

迁移旧版前，可运行 `./steamos-toolbox --inspect decky-retirement`，仅核对 [官方 CLI 安装器](https://github.com/SteamDeckHomebrew/decky-installer/blob/main/cli/install_release.sh) 生成的稳定版或预发行版系统服务。检测已加载单元、无覆盖配置、已生效的内容、启用状态和进程；只能确认已停止且已禁用的标准服务是否适合规划退役。它不停止、不禁用、不卸载，也不运行钩子；不确认加载器二进制是否可信。需要同时用 `--inspect decky-services` 检查用户服务。系统总线不可用、服务已定制或状态不全时，不能把结果当作可迁移。

若识别到旧服务仍在运行，可先预览 `./steamos-toolbox-admin decky-legacy quiesce 账户名`，然后由管理员显式加 `--apply`。只停止匹配官方安装模板、没有覆盖和关联服务、且 cgroup 内只有加载器主进程的实例。遇到正在运行的插件子进程或无法确认状态时拒绝操作。停止前将原服务文件和状态保存在 root 私有目录 `/etc/systemd/system/.steamos-toolbox-decky-quiesced`，不会覆盖旧备份。此操作不禁用开机启动、不重启或重载 systemd、不调用旧加载器；旧服务仍启用时，下一次开机仍可能启动。完成迁移前仍须禁用开机启动，再按下文归档。

如果该服务已停止且只有标准开机链接，可先预览 `./steamos-toolbox-admin decky-legacy retire-boot-link 账户名`，再由管理员明确加 `--apply`。它只移动 multi-user.target 下的该服务链接，归档到 root 私有的 `/etc/systemd/system/.steamos-toolbox-decky-boot-link`，同时保留原服务配置和启用记录。不接管其它链接、别名或配置；不启动、重载或改动用户服务。检查的是磁盘上的开机状态，运行中的 systemd 可能仍显示旧缓存。合适时重启，再确认禁用并归档旧单元。工具箱不会自动恢复旧 root 服务的开机启用。

如果旧系统单元已由管理员停止并禁用，先预览 `./steamos-toolbox-admin decky-legacy park 账户名`，然后用已核验的管理员程序加 `--apply`。只接受自动核验通过的旧式单元，不接管仍运行、有覆盖配置或改过内容的服务。工具箱把原配置字节移到 `/etc/systemd/system/.steamos-toolbox-decky-retired/plugin_loader.service`，不同版本不覆盖，且不会读入这个配置来运行旧加载器。不会修改启用链接、用户单元、加载器、插件或设置，也不会重载或重启系统。请在合适的时候重启，确认旧系统单元已经消失再继续。归档保留用于人工恢复；工具箱不重新注册旧 root 单元。

**旧用户单元**　[旧工具箱的卸载逻辑](https://github.com/Zhucy123/steamdeck_toolbox/blob/2bc3e2d20f17ad4603fdf8f309124cd237a64639/steamdeck_gui.py) 也处理 `~/.config/systemd/user/plugin_loader.service`。这一路径不能证明是官方安装。当前用户可先运行 `--inspect decky-user-retirement`。只接受 x86_64 SteamOS 上使用默认配置目录的普通本地账号，且单元必须已停止、已禁用、没有覆盖、关联启动或等候作业，当前系统旧服务和工具箱用户服务均不存在。只识别直接执行本人 `homebrew/services/PluginLoader` 的受限配置。自定义命令、额外参数、钩子和复杂启用关系会被拒绝。

在「游戏平台」选择「移出旧版已禁用的用户服务」，或预览 `--action decky-user-park`，确认后加 `--apply`。服务文件原样移至同目录下私有的 `.steamos-toolbox-decky-user/`，文件名记录 inode、权限和 SHA-256。程序不会重载服务、删除加载器或更改插件。待用户服务管理器刷新后，再用 `--inspect decky-services` 确认旧单元已消失。若要回退，请先移除冲突的新服务，使用 `--action decky-user-restore` 预览并确认。只恢复未改动的单元到缺失位置，不启用或启动它。旧加载器内容和来源未在此步骤核验。

退役旧系统和用户服务后，用 `--action decky-service-install-stopped --apply` 安装未启动、未启用的工具箱 Decky 用户服务。若已安装并停止该服务，可用 `--decky-state-restore decky-state-ID settings --apply`（或 `data`）把一类备份恢复到当前用户不存在的同名目录。不会合并或覆盖已有数据。需要撤销时用 `--decky-state-park decky-state-ID settings --apply`，只移回同一收据恢复且未改变的数据，放到私有备份中，不删除。若要重新放回已撤回的目录，使用 `--decky-state-reapply decky-state-ID settings` 或将最后一项换成 `data`。预览后加 `--apply`，只在目标缺失、备份和撤回目录仍与记录匹配时移动。首次恢复过程中若有其他程序创建了目标目录，请先检查保留的副本，不要强行覆盖。恢复、撤回和重新放回均不改变服务状态。恢复完成后，用 `--action decky-service-activate --apply` 验证此单元、启用并启动；若旧目录仍在，保留现有目录或用恢复演练查看，不要强行覆盖。两种安装都会为原生 Steam 创建本地调试标记，但迁移模式不会提前启动加载器。

更新时先停止工具箱 Decky 用户服务，再预览 `--action decky-service-update`，确认后加 `--apply`。它核验官方较新的稳定 Linux x86_64 加载器，只原子切换程序和收据，保留原启用状态；不启动服务、不改插件、设置和 Steam 调试标记。如果需要回退，保持服务停止，使用 `--action decky-service-rollback-update` 预览后明确确认。它不接管旧 root 或旧用户服务。卸载保留可核对的历史加载器备份；不处理官方 root 安装。


### 原版 Decky 图形插件

从上游下载 [Decky LSFG-VK v0.14.4](https://github.com/xXJSONDeruloXx/decky-lsfg-vk/releases/tag/v0.14.4) 或 [Decky-Framegen v0.17](https://github.com/xXJSONDeruloXx/Decky-Framegen/releases/tag/v0.17) 的原始 ZIP。停止 Decky，使用游戏页面的安装/更新选项，输入 `lsfg@/绝对路径.zip` 或 `framegen@/绝对路径.zip`。CLI 对应 `--action decky-vendor-install` 或 `decky-vendor-update`，默认预览。安装仅使用固定发布摘要和 ZIP 中经逐个校验的内置组件，不读取依赖链接、不运行插件、不启动服务。移出和恢复使用现有插件操作，目录名为 `Decky LSFG-VK`、`Decky-Framegen`。实机加载、游戏兼容性和插件内部操作单独验收；LSFG 功能可能还需用户拥有正版 Lossless Scaling。

Lossless Scaling 本体通过 [Steam 官方商店](https://store.steampowered.com/app/993090/Lossless_Scaling/)（应用 ID 993090）取得。游戏页面的 Lossless Scaling 选项可打开 Steam 的安装提示、启动或访问官方商店；工具箱不会购买、登录、重新打包或删除 Steam 游戏目录。CLI 的 `--action game-install lossless`、`--action game-launch lossless` 和 `--action game-guide lossless` 默认只预览。若使用 LSFG-VK 且 Steam 库中没有配套 DLL，可在 Steam 对该软件的属性页选择插件文档要求的 `lsfg-vk` 分支。工具箱可报告本地 Steam AppState 和 DLL 存在性，但不验证许可证、分支来源或运行效果；卸载在 Steam 库中完成。


### Clover 官方引导文件准备

从 [Clover 官方 5176 发布页](https://github.com/CloverHackyColor/CloverBootloader/releases/tag/5176) 下载 `CLOVERX64.efi.zip`。用图形界面的 Clover 准备项，或运行 `steamos-toolbox --action clover-release-stage /完整路径/CLOVERX64.efi.zip --apply`。工具校验 ZIP 与其中唯一的 x86-64 UEFI 引导文件，将其保存到私有 `clover-release-…` 目录；`--action clover-release-verify clover-release-编号 --apply` 可重新校验。

若要查看发行包中的 x86-64 UEFI 驱动和主题，另行下载同一官方发布页的 `CloverV2-5176.zip`，运行 `steamos-toolbox --action clover-upstream-stage /完整路径/CloverV2-5176.zip --apply`。程序先校验整包 SHA-256，再把引导文件、UEFI 驱动（可选驱动仍在 `drivers/off/UEFI`）、主题和配置示例保存到私有 `clover-upstream-…/EFI/CLOVER`，并记录逐文件 SHA-256。不会生成实际启用的配置，也不提取回退引导、Legacy BIOS 内容、EFI Shell、macOS 安装脚本或 kext。此目录不是旧盘备份，不能作为整目录替换输入，不会写入 EFI 或固件。

如需替换次要 EFI 中现有的 Clover，可改用 `--action clover-upstream-candidate /完整路径/CloverV2-5176.zip --apply` 私有生成 `clover-vendor-编号`。候选使用全新菜单配置（不自动启动），不迁入旧设置、主题或自定义驱动。先做整个目标 EFI 的文件备份，再用 `--action clover-tree-replace '/esp|clover-vendor-编号|esp-files-编号'` 预览，确认接受配置变化后再加 `--apply`。仅限符合上文启动条件的次要 EFI；旧树留存供同次启动/挂载回滚，候选不用于在空分区首次安装。

不会运行引导文件、部署其他驱动或脚本、写入 EFI、修改 Secure Boot 或调整启动顺序。暂存成功不代表 Clover 已安装，也不代表实际设备可以引导。

### Clover 虚拟机引导演练

用 `steamos-toolbox --action clover-release-rehearse clover-release-编号 --apply` 从未改动的官方暂存文件生成私有 `clover-vm-…` 目录。里面只有用于虚拟介质的回退文件、Clover 引导文件、禁用自动启动的最小配置及发布记录，不需要主系统安装 QEMU。请只将此树用于独立虚拟机的临时磁盘，不要覆盖真实 EFI 分区；验证虚拟菜单也不等于能启动真实 SteamOS 或 Windows。

### Clover 首次安装文件（CLI）

在已验证的官方暂存和准确匹配当前 EFI 分区的文件备份就绪后，可预览
`steamos-toolbox --action clover-install-new '/esp|clover-release-编号|esp-files-编号'`。
只有加 `--apply` 才会写入。要求当前 UEFI 明确报告 Secure Boot 已关闭、标准 VFAT 根挂载已可写、目标没有 `EFI/CLOVER`。不会替你关闭 Secure Boot、覆盖现有安装、写入回退文件、创建启动项或改变启动顺序。

同一次启动和挂载中，可用 `steamos-toolbox --action clover-install-rollback '/esp|clover-install-编号' --apply` 撤销此操作。只撤销与记录完全一致的安装；文件一旦被外部修改，不自动移除，也不会删除其他引导文件。此操作不等同于已能从实际机器启动 Clover。


### x86_64 离线交接与完整安装

维护者在 Git 工作树中提交或暂存全部源文件，运行 `bash ci/local-batch.sh --handoff /私有父目录/新的交接目录`。需要 Git、GNU tar、gzip、readelf 和本地批量测试依赖。测试通过后只保存本次验过的 Linux x86_64 压缩包、待签名的 `release.manifest`、`build-info.txt`、`verification.tsv` 和 `SHA256SUMS`。打包时固定时间、属主、权限和顺序，对同一批输入打包两次并比较。脚本不承诺不同编译环境产出相同二进制。请另存测试日志中的跳过项。

在交接目录运行 `sha256sum --strict -c SHA256SUMS`，对照源码提交的 `git rev-parse 'HEAD^{tree}'` 和构建记录中的 `git_tree`，核对运行库版本与目标系统。摘要只能发现文件变化。交接包尚未签名，不要将它当作可信的更新源。正式签名步骤见下节。

**离线完整安装**　先从独立可信渠道取得校验程序和发布者公钥。把经签名的发布目录（`release.manifest`、`release.sig` 和清单指定的归档）复制到本人拥有的 `0700` 目录。目标父目录也要归本人所有、权限 `0700`，目标本身必须不存在。使用普通用户和绝对路径。

```sh
./steamos-toolbox --install-release-feed "$FEED" --public-key "$KEY" --to "$NEW_DIR"
./steamos-toolbox --install-release-feed "$FEED" --public-key "$KEY" --to "$NEW_DIR" --apply
```

第一行在临时目录验证整包，第二行重新核验后原子发布独立副本。保留主程序、管理员辅助程序、旧版和 Clover 入口、文档及许可证。两份程序仅本人可读和执行，辅助程序不获额外权限。不会启动程序、创建系统服务、改动桌面快捷方式或切换托管收据。不同版本可并存，回退时重新使用原目录即可。此入口允许安装旧的已签版本，请自行核对目标版本。如需自动拒绝降级并记录上一版，请使用下方托管桌面升级。

### 离线验证发布包

维护者可先在离线机器上运行 `./steamos-toolbox --prepare-release-manifest ARCHIVE > release.manifest`。命令检查发行包文件名、x86-64 二进制布局和压缩包完整性，再输出待签名的原始字节；不会读取密钥、安装或执行包内程序。签名前仍须独立核对包的构建来源。已有可信 Ed25519 私钥时，在离线环境运行 `openssl pkeyutl -sign -rawin -inkey /私钥路径 -in release.manifest -out release.sig`。只分发压缩包、原样清单和 64 字节签名，不上传私钥。正式签名密钥、公钥分发和后台自动更新尚未启用。

可用 `--check-cached-update CACHE --public-key HEX --to PRIVATE_DIR --current CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE` 检查指定的本地缓存和已选中的桌面程序。缓存和选择目录须为自己所有、权限 `0700` 的绝对规范目录。缓存直接存放发布包和同名加 `.manifest`、`.sig` 后缀的清单与原始签名，最多检查 128 个条目。只认可显式可信公钥、较新版本及兼容发布渠道；若版本号最高的候选损坏或缺件，报错而不悄悄降级。检查不改动缓存或选中的程序，不联网、不后台运行、不安装。

#### 可选：启动时离线检查

默认不检查。在初始化托管版本（见下文）后，按需新建 XDG 配置目录下的 `steamos-toolbox/offline-startup-update.json`（默认 `~/.config` 下），文件权限 `0600`。所有路径都填绝对路径，公钥必须是独立确认的 Ed25519 公钥，不要采用随安装包提供的钥匙。

```json
{
  "cache": "/home/user/toolbox-cache",
  "managed_store": "/home/user/toolbox-store",
  "public_key": "替换为64位小写十六进制公钥"
}
```

普通窗口在后台核对已选中的版本，系统信息页显示结果；独立 Clover 设置不检查。可运行 `--check-startup-cache` 检查同一配置而不用打开界面。移走配置文件即关闭。不会联网、下载、替换当前程序或执行候选；缓存与托管目录必须是两个本人拥有的规范绝对目录，权限 0700。检查跟随已经验签的托管版本和回退记录，升级或回滚后无需编辑配置。仍可使用旧的 selection、current_archive、current_manifest、current_signature 四字段代替 managed_store；旧模式升级后仍须更新这三条基线路径，两种模式不能混用。


离线托管版本试验（命令行）：在本人拥有的空白 `0700` 绝对路径下，可用 `--managed-release init ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR` 预检。加 `--apply` 后，工作目录内会保存经过核验的桌面程序、原始签名包和签名元数据，并一次切换记有当前版本与上个版本的记录。后续将 `init` 换成 `upgrade`；无须另填当前版本的三份文件。用 `--managed-release status --public-key HEX --to PRIVATE_DIR` 核验记录；`rollback` 加 `--apply` 可回退一次。旧版本文件会保留，本试验不自动清理。私有记录不是防止同一用户手动降级的机制。该命令不会运行程序、安装管理员助手或联网；启动检查和托管快捷方式可以跟随托管版本。旧流程不受影响。

要使用固定桌面入口，将一份独立核验过的工具箱程序保存在托管目录之外的固定路径，并用该程序运行 `--managed-release shortcut --public-key HEX --to PRIVATE_DIR --apply`；不带 `--apply` 仅预检。生成的「SteamOS 工具箱（托管版）」不会替换原图标，也不会更新这份独立程序。打开时会按当前收据验签并核对即将运行的桌面文件；也可直接运行 `--managed-release launch --public-key HEX --to PRIVATE_DIR`，加 `--version` 只显示已激活程序的版本。此入口不安装或调用管理员助手，并禁止通过执行文件获得新权限；系统级配置仍走独立的授权步骤。移动独立程序或更换公钥后，需重新创建入口。

已有独立签名的 Linux x86_64 包时，维护者可用 `--stage-release-feed ARCHIVE MANIFEST SIGNATURE --public-key HEX --to /私有父目录/新版本目录` 预检发布目录。父目录归本人所有、权限 0700。加 `--apply` 后才原子创建新版本目录，内含清单、原始签名、同名归档三份逐字节相同的文件；不会覆盖已有目录，也不会上传、部署或启动任何程序。命令检查签名、内容和归档布局，不读取私钥。独立核验公钥指纹后，维护者可另行决定是否部署到自己的 HTTPS 服务。此步骤不建立项目正式渠道或启用自动更新。

如果维护者已提供独立核验的公钥和 HTTPS 地址，可运行 `--managed-release fetch HTTPS_DIRECTORY --public-key HEX --to PRIVATE_DIR`。此命令只下载并核验版本清单与签名，不下载程序，也不改当前版本。加 `--apply` 才从同一目录下载并核验压缩包，然后切换桌面版本、保留上版以便撤回。地址须以 / 结尾，不使用登录、查询参数、代理或重定向；目录应提供 release.manifest、release.sig 和清单所列的同名压缩包。会检查系统 TLS 信任及独立发布签名；不会自动联网、启动程序或升级管理员助手。项目尚未提供正式渠道和公钥，该命令只供已有受信任分发渠道者使用。

如要在启动时检查该 HTTPS 渠道，单独创建 `steamos-toolbox/https-startup-update.json`（XDG 配置目录下，权限 0600），仅填 `https_directory`、`managed_store` 和 `public_key` 三个字段。启用后优先于桌面离线提示，但 `--check-startup-cache` 仍只读离线缓存。可用 `--check-startup-https` 单独诊断；只请求原点的清单与签名，拒绝相同版本的不同签名内容或降级，不下载程序、不安装或写配置。删掉此文件即停用。没有预设渠道或项目公钥。

已有通过签名选中的桌面版时，可用 `--upgrade-release NEW_ARCHIVE NEW_MANIFEST NEW_SIGNATURE --public-key HEX --to PRIVATE_DIR --replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE` 离线预检。它用同一个可信公钥验证两套文件，比对私有目录中的桌面程序及当前包的程序字节，拒绝相同版本、降级和稳定版切换到 Beta。加 `--apply` 才重新验证并原子替换私有桌面程序；不会下载、启动或修改管理员程序。这里比较的是你提供的已签名当前包，不是联网更新渠道或全局防回退记录；有意回退仍使用独立的 `--select-release` 流程。

`./steamos-toolbox --verify-release ARCHIVE MANIFEST SIGNATURE --public-key HEX` 使用你从独立可信渠道取得的原始 Ed25519 公钥（32 字节，64 个小写十六进制字符）验证签名，并核对压缩包的文件名、大小和 SHA-256。不要信任与待验包同时下载、但未经独立验证的公钥。成功只说明文件与所提供公钥签名的清单一致；不会解压、运行、安装或自动更新。项目目前尚未设置正式发布签名公钥，CI 的临时密钥不作为项目发布信任来源。

清单格式为下列六行（ASCII，每行一个 LF，包括末行；SHA-256 为 64 个小写十六进制字符）。签名文件是对清单原字节的 64 字节原始 Ed25519 签名：

```text
SteamOS Toolbox release manifest v1
target=linux-x86_64
version=0.2.0-beta.104
archive=steamos-toolbox-0.2.0-beta.104-linux-x86_64.tar.gz
size=<压缩包的精确字节数>
sha256=<压缩包的 SHA-256>
```


如需准备更新，可用 `--stage-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to /绝对路径/新目录`。仅普通用户可用，父目录须已经存在、归自己所有且他人不可写；目标目录必须不存在。它从同一份已验证的私有副本只提取两个 x86-64 ELF 程序，不安装、不运行、不创建链接、不触及现有版本。管理员程序仍须按管理员自己的可信部署流程处理，不要从普通用户可写的暂存路径直接用 sudo 运行。

如需在专用用户目录内切换版本，先创建一个由你所有、权限为 `0700` 的空目录，再使用 `--select-release ARCHIVE MANIFEST SIGNATURE --public-key HEX --to PRIVATE_DIR`。它只在目录中放置 `selected-steamos-toolbox`，不会启动桌面或改动已有安装。切换时追加 `--replace CURRENT_ARCHIVE CURRENT_MANIFEST CURRENT_SIGNATURE`，对两个包重新验签，并确认当前程序与当前包完全一致才原子切换。回滚时把新旧包参数对调即可；请保留两个原包及签名。整个操作使用同一个独立可信公钥；不支持自动下载、自动迁移系统安装或更新管理员程序。

Clover 单文件升级入口支持将官方 [5175](https://github.com/CloverHackyColor/CloverBootloader/releases/tag/5175) x86-64 单引导文件升级为已校验的 [5176](https://github.com/CloverHackyColor/CloverBootloader/releases/tag/5176)。选择已挂载可写的 ESP，保存并核对整个分区的文件备份，暂存 5176，然后用 `--action clover-loader-update '/esp|clover-release-ID|esp-files-ID' --apply`。仅在已关闭 Secure Boot 时允许应用；不覆盖配置、驱动、其他启动器或改 BootOrder。输出的回滚目录可在同次启动、同一挂载内用 `--action clover-loader-rollback '/esp|clover-loader-ID' --apply` 恢复原引导文件。若更新时有可靠 GPT 分区与 FAT 卷标识，换挂载或重启后也可申请恢复，但仅当两个标识和更新后整个 EFI 分区文件树一致。未记录稳定标识的收据只接受原挂载及同次启动。拒绝非原版和已被改动的引导文件；这不是整目录重装，不适用于克隆盘判别。

### 原始 ESP 镜像演练

对另行取得的 FAT32 EFI **分区镜像文件**（不是整盘镜像），用 `--action esp-image-import /绝对路径/esp.img --apply` 保存到工具箱私有目录。工具核对主、备引导扇区的几何和精确大小（最多 2 GiB），并记录整个镜像的 SHA-512。随后 `--action esp-image-verify esp-image-ID --apply` 复核，或 `--action esp-image-rehearse esp-image-ID --apply` 还原成新的普通镜像文件。摘要用于发现改动，不证明镜像来源、文件系统无错误或能启动。工具不写入分区、不挂载和不改固件。

也可用 `--action esp-image-capture 'GPT-PARTUUID|FAT-UUID' --apply` 通过 UDisks 从一个明确的未挂载 GPT EFI 分区采集原始镜像。仅给予只读访问，并核对分区类型、系统录入和实际卷标识；如果当前已挂载，不会替你卸载。普通文件和实际块设备操作都把数据保存在当前用户的私有目录。原始镜像可能含删除文件残留，不应公开分享。该操作尚待 SteamOS 实机授权流程验收。


### Arch Linux 运行环境验证

CI 额外在[官方 Arch Linux 容器](https://hub.docker.com/_/archlinux)中，以普通用户离线运行同一个 x86_64 发布包，检查动态库、实际 X11 窗口，以及用 OpenSSL 独立对照 Arch 生成的 TLS 包。记录所用软件包版本，不安装 Python，不刷新或改变系统证书。这是对 Arch 用户空间的补充验证，不等于 SteamOS 内核、Game Mode、设备驱动或真实机器验收。

在 Clover 设置页，「准备官方整套文件」「迁移菜单偏好」可以生成候选；页面只在发现可写且具备独立 SteamOS 启动证据的次要 EFI 时显示首次安装和撤回。先查看分区、候选与备份编号，再确认。

已有按官方 ZIP 生成的手动菜单候选和最新的整分区文件备份时，`--action clover-vendor-install-new '/esp|clover-vendor-ID|esp-files-ID'` 可预览次要 EFI 上的整套首次安装。只有当前 SteamOS 从另一 GPT 分区启动、是启动顺序首项、没有 BootNext、且 Secure Boot 可证实已关闭时，才能显式应用。仅新建缺失的 EFI/CLOVER，不改启动顺序、备用引导器或固件变量。以 `--action clover-vendor-install-park '/esp|clover-vinstall-ID'` 预览撤回；重挂载或重启后也须核对 GPT 与 FAT 标识、原厂候选和其他 EFI 文件，并重新验证独立 SteamOS 启动。拒绝移动改动后的目录，不删除移出的文件。不是主 EFI 重装或实机引导验证。

### 兼容性构建（维护者）

离线 x86_64 交接包的两个 ELF 程序都必须满足 **GLIBC 2.35** 上限。Ubuntu 22.04 构建环境可直接使用；在较新的 Linux 上可用本地 Zig 链接器（维护者构建时才用，用户不需要安装 Zig）：

```sh
export TOOLBOX_ZIG=/absolute/path/to/zig
export CARGO_BUILD_TARGET=x86_64-unknown-linux-gnu
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$PWD/ci/zig-glibc235-linker.sh"
export CC_x86_64_unknown_linux_gnu="$CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"
export AWS_LC_SYS_CC="$CC_x86_64_unknown_linux_gnu"
export TOOLBOX_JAMMY_ROOT=/absolute/path/to/verified/ubuntu-base
bash ci/local-batch.sh --handoff /absolute/path/to/new-output
```

先从 [Ubuntu Base 官方发布页](https://cdimages.ubuntu.com/ubuntu-base/releases/22.04/release/)核验 Ubuntu 22.04 x86_64 归档及其校验文件，再解压到独立目录。脚本检查 ELF 符号，并通过对应 Ubuntu 加载器、真实库和隔离 HOME 启动 CLI；如该隔离目录另有 Ubuntu 的 Fontconfig、X11 和 Wayland 库，可设 `TOOLBOX_JAMMY_GUI_LIBS=1` 核对其加载路径。依赖核对不代替 SteamOS 桌面或真实设备验收，也不触发 GitHub Actions。
