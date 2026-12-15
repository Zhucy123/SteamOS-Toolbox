# 游戏库、兼容层与 Decky

## 游戏库与缓存

Steam 缓存操作只在已识别、当前用户拥有的游戏库内执行，先退出 Steam 和游戏。备份是在同一文件系统移出目录，不立即释放空间。永久清理只允许已验证的工具箱备份，不会删除活动缓存或前缀；旧版无凭据的着色器备份可先恢复再备份。删除 Proton 备份可能永久丢失其中的本地存档、模组和设置，必须额外输入 `#DELETE-SAVES`，再确认执行。需要保留已生成的新前缀时，不要覆盖它；应用会拒绝恢复。

## Proton 版本管理

原生 Steam 兼容层支持 GE-Proton、[CachyOS Proton SLR](https://github.com/CachyOS/proton-cachyos/releases) 和 [DW Proton 的发布方镜像](https://github.com/dawn-winery/dwproton-mirror/releases) 的稳定 x86_64 版本。CachyOS 不自动使用 v3/v4 或 nightly；DW 下载自其项目链接的 GitHub 发布镜像，不使用第三方代理或种子。先对照发布元数据的摘要再解包，安装不覆盖现有版本，卸载只针对工具箱有记录的同版本。窗口里显式选原生或 Flatpak Steam；CLI 默认原生，加 `-flatpak` 后缀才使用 Flatpak Steam。Flatpak 需已安装 `com.valvesoftware.Steam` 并至少启动一次以初始化用户目录；不会向另一个范围回退。工具箱管理的是各客户端用户目录内的兼容层，不卸载 Flathub 的 Proton 扩展或 Steam 自带版本。

在 Proton 卸载页可用完整目录名移出或恢复外部安装的 GE-Proton、CachyOS SLR 和 DW Proton。先退出 Steam 和游戏；操作只把兼容层目录移到同一 Steam 根目录下的私有停放区，不删除、不覆盖、不改游戏前缀或启动参数。已移出版本可在管理报告中查到。CLI 对应 `--action proton-external-park 名称` 或 `--action proton-external-restore 名称`，Flatpak Steam 用相应的 `-flatpak` 后缀。默认预览，不验证外部文件来自何处，也不运行它们。

## 离线安装 Proton 兼容工具

如果 SteamOS 设备无法联网，在另一台设备从发行页获取支持的 x86-64 包：[GE-Proton 11-17](https://github.com/GloriousEggroll/proton-ge-custom/releases/tag/GE-Proton11-17)、[CachyOS Proton SLR 11.0](https://github.com/CachyOS/proton-cachyos/releases/tag/cachyos-11.0-20261015-slr) 或 [DW Proton 11.0-18](https://github.com/dawn-winery/dwproton-mirror/releases/tag/dwproton-11.0-18)。工具箱只接受这三份稳定包与发行记录完全一致的大小和 SHA-256，不接受自行提供的哈希、`latest` 或其他版本。

把包复制到设备后，先退出 Steam，并预留原压缩包大小及解压空间。可用以下任一方式预览：

- 桌面：进入「Proton → 安装版本」，选择 Steam 客户端和兼容层，点「本地安装包」。核对支持的文件名，输入安装包的绝对路径。若按原文件名放在 `~/Downloads`，可点同名按钮填入路径。点「核对安装方案」，检查客户端、版本和路径。
- 命令行：运行 `./steamos-toolbox --action proton-offline 'GE-Proton11-17|/绝对路径/GE-Proton11-17-x86_64.tar.gz'`。若使用 Flatpak Steam，改为 `proton-offline-flatpak`。确认后加 `--apply`。

预览不读取安装包。确认执行后才核对大小和 SHA-256，不联网、不执行包内程序、不覆盖已有版本。完成后重启所选 Steam 客户端。

## Windows 游戏启动器

没有系统 Wine 时，在「软件安装 → 第三方游戏平台 → 安装第三方游戏平台」选中厂商，再选「只下载 EXE（Bottles）」。确认后工具箱只保存厂商安装器与 SHA-256，显示完整文件路径，不启动安装器。可从软件库按用户安装 [Bottles Flatpak](https://flathub.org/apps/com.usebottles.bottles)，为每个平台新建一个独立容器，在容器内用「运行可执行文件」选择下载的 EXE。在文件选择器中可粘贴完整路径；不需要给 Flatpak 授权整个主目录。Bottles 自行管理兼容运行时和前缀，工具箱不会查看、覆盖或卸载这些容器。本流程不代表所有启动器已通过兼容性验收。

由工具箱直接安装和管理这三个 Windows 启动器时，需要可用的本机 Wine 与桌面会话，下载源分别来自 [Ubisoft](https://www.ubisoft.com/en-us/ubisoft-connect)、[Epic Games](https://store.epicgames.com/en-US/download) 和 [Battle.net](https://download.battle.net/en-us/desktop)。工具箱只接受已核对的 HTTPS 分发地址、重定向和 Windows EXE 格式，记录实际下载的 SHA-256，不当作厂商签名。独立前缀只隔离配置，不是进程沙盒。卸载会移出并保留整个前缀，已有备份时不会覆盖；恢复也不会覆盖活动前缀。它不会代为登录、安装游戏或导入旧版预制前缀。安装器在云端完成下载检查，未执行，Wine 兼容性需实机验收。

## LSFG-VK 图形扩展

当前用户安装的 Flatpak Steam 可以添加 [Flathub 的 LSFG-VK 扩展](https://github.com/flathub/org.freedesktop.Platform.VulkanLayer.lsfgvk)。工具箱读 Steam 运行时，匹配 24.08 或 25.08 的签名扩展；不接管已装版本，撤销前核对分支、来源和提交。需要已有 Lossless Scaling，按 [LSFG-VK 上游指南](https://lsfg-vk.dev/docs/installation/) 自行配置；不会自动启用游戏参数、购买软件或安装 Decky 插件。此操作不是原生 Steam Vulkan 层安装。

原生 Steam 路线会把官方 LSFG-VK 2.0.0 的原样动态库和清单放到工具箱私有目录，而非用户全局 Vulkan 搜索路径。安装后也不会自动加载。已有合法 Lossless Scaling 的用户可按发行方说明手动选择游戏，并为单个游戏设置 Vulkan 加载器的 `VK_ADD_IMPLICIT_LAYER_PATH` 指向命令输出的私有清单目录。此功能不安装 Decky 插件，不下载或修改 Lossless Scaling 的游戏文件。真实游戏兼容性待实机验证。

## Decky 安装与插件管理

Decky 插件本地管理仅支持已有、当前用户可维护的标准安装。安装/更新需要可信上游 ZIP 与单独核对的 SHA-256；官方商店入口按 ID 和确切版本解析下载，只接受上游标准 CDN 和目录 SHA-256，不支持任意下载地址。可在原生 Steam 的 x86_64 SteamOS 安装或卸载单独的非 root Decky 用户服务；不覆盖既有官方服务，不支持 root 插件或 ZIP 之外的二进制。安装会为当前用户启用 Steam CEF 本地调试，需重启 Steam；卸载只撤销本工具箱创建且未被改动的标记，并保留插件与设置。用户服务暂不使用 Decky 内置更新器。退出 Decky 后才允许操作；更新与卸载都会保留插件目录备份，不删除设置。恢复可交换同一插件的两份版本；已有备份时不再覆盖，请先自行归档旧副本。

另有管理员助手命令 `decky-system install|update|rollback|remove|restore ACCOUNT`，默认只预览。只管理由工具箱创建的系统单元，限制为标准本地普通账号。安装时从标准输入读取 [Decky 官方发布](https://github.com/SteamDeckHomebrew/decky-loader/releases)的 x86_64 PluginLoader 3.3.0 或 3.3.1，升级仅允许从前者到后者，回退需要保留的旧版。应用时核对固定大小和 SHA-256。单元保持禁用，移除只归档单元，保留版本文件与用户数据。遇到活动服务、配置冲突或 systemd 尚未重新读取单元时会拒绝操作。该入口不重载服务、不设置 Steam CEF、不启用插件，也不支持以 root 身份运行插件。切勿以管理员身份直接运行用户可写目录中的程序。

## Decky 服务诊断

`./steamos-toolbox --inspect decky-services` 只读检查系统和当前用户的 `plugin_loader.service`，以及工具箱自己的用户服务。报告加载、运行、启用、服务定义所在层、覆盖与待重载状态；管理器不可访问时不会误报为未安装。服务名称或定义位置不能证明加载器来自官方。诊断不会启动、停止或迁移服务。

在「插件相关 → Decky 插件商店 → Decky 管理」的「备份 Decky 数据」菜单选择操作，核对目标并确认后才会执行。备份结果中的 `decky-state-…` 是原始编号；本次运行中可以直接选用刚创建的备份。演练只创建独立私有副本，不能用演练目录名替代原始编号。恢复、移出和放回需要明确选择设置（`settings`）或运行数据（`data`），且须满足下文的服务与目录检查。

升级或迁移前，可以先用 `--decky-state-backup --apply` 备份当前用户 `~/homebrew/settings` 与 `~/homebrew/data`，再用 `--decky-state-rehearse decky-state-ID --apply` 核验并复制到另一个私有目录。建议先退出 Decky，避免配置在复制时变化。工具箱不复制服务、插件目录和日志，不改现有数据、不改变权限、不接管 root 程序。若旧安装的目录归 root 所有或包含不安全条目，备份会停止；不要用 sudo 运行桌面程序。

迁移旧版前，可运行 `./steamos-toolbox --inspect decky-retirement`，仅核对 [官方 CLI 安装器](https://github.com/SteamDeckHomebrew/decky-installer/blob/main/cli/install_release.sh) 生成的稳定版或预发行版系统服务。检测已加载单元、无覆盖配置、已生效的内容、启用状态和进程；只能确认已停止且已禁用的标准服务是否适合规划退役。它不停止、不禁用、不卸载，也不运行钩子；不确认加载器二进制是否可信。需要同时用 `--inspect decky-services` 检查用户服务。系统总线不可用、服务已定制或状态不全时，不能把结果当作可迁移。

若识别到旧服务仍在运行，可先预览 `./steamos-toolbox-admin decky-legacy quiesce 账户名`，然后由管理员显式加 `--apply`。只停止匹配官方安装模板、没有覆盖和关联服务、且 cgroup 内只有加载器主进程的实例。遇到正在运行的插件子进程或无法确认状态时拒绝操作。停止前将原服务文件和状态保存在 root 私有目录 `/etc/systemd/system/.steamos-toolbox-decky-quiesced`，不会覆盖旧备份。此操作不禁用开机启动、不重启或重载 systemd、不调用旧加载器；旧服务仍启用时，下一次开机仍可能启动。完成迁移前仍须禁用开机启动，再按下文归档。

如果该服务已停止且只有标准开机链接，可先预览 `./steamos-toolbox-admin decky-legacy retire-boot-link 账户名`，再由管理员明确加 `--apply`。它只移动 multi-user.target 下的该服务链接，归档到 root 私有的 `/etc/systemd/system/.steamos-toolbox-decky-boot-link`，同时保留原服务配置和启用记录。不接管其它链接、别名或配置；不启动、重载或改动用户服务。检查的是磁盘上的开机状态，运行中的 systemd 可能仍显示旧缓存。合适时重启，再确认禁用并归档旧单元。工具箱不会自动恢复旧 root 服务的开机启用。

如果旧系统单元已由管理员停止并禁用，先预览 `./steamos-toolbox-admin decky-legacy park 账户名`，然后用已核验的管理员程序加 `--apply`。只接受自动核验通过的旧式单元，不接管仍运行、有覆盖配置或改过内容的服务。工具箱把原配置字节移到 `/etc/systemd/system/.steamos-toolbox-decky-retired/plugin_loader.service`，不同版本不覆盖，且不会读入这个配置来运行旧加载器。不会修改启用链接、用户单元、加载器、插件或设置，也不会重载或重启系统。请在合适的时候重启，确认旧系统单元已经消失再继续。归档保留用于人工恢复；工具箱不重新注册旧 root 单元。

**旧用户单元**　[旧工具箱的卸载逻辑](https://github.com/Zhucy123/steamdeck_toolbox/blob/2bc3e2d20f17ad4603fdf8f309124cd237a64639/steamdeck_gui.py) 也处理 `~/.config/systemd/user/plugin_loader.service`。这一路径不能证明是官方安装。当前用户可先运行 `--inspect decky-user-retirement`。只接受 x86_64 SteamOS 上使用默认配置目录的普通本地账号，且单元必须已停止、已禁用、没有覆盖、关联启动或等候作业，当前系统旧服务和工具箱用户服务均不存在。只识别直接执行本人 `homebrew/services/PluginLoader` 的受限配置。自定义命令、额外参数、钩子和复杂启用关系会被拒绝。

在「插件相关 → Decky 插件商店 → Decky 管理」选择「移出旧版已禁用的用户服务」，或预览 `--action decky-user-park`，确认后加 `--apply`。服务文件原样移至同目录下私有的 `.steamos-toolbox-decky-user/`，文件名记录 inode、权限和 SHA-256。程序不会重载服务、删除加载器或更改插件。待用户服务管理器刷新后，再用 `--inspect decky-services` 确认旧单元已消失。若要回退，请先移除冲突的新服务，使用 `--action decky-user-restore` 预览并确认。只恢复未改动的单元到缺失位置，不启用或启动它。旧加载器内容和来源未在此步骤核验。

退役旧系统和用户服务后，用 `--action decky-service-install-stopped --apply` 安装未启动、未启用的工具箱 Decky 用户服务。若已安装并停止该服务，可用 `--decky-state-restore decky-state-ID settings --apply`（或 `data`）把一类备份恢复到当前用户不存在的同名目录。不会合并或覆盖已有数据。需要撤销时用 `--decky-state-park decky-state-ID settings --apply`，只移回同一收据恢复且未改变的数据，放到私有备份中，不删除。若要重新放回已撤回的目录，使用 `--decky-state-reapply decky-state-ID settings` 或将最后一项换成 `data`。预览后加 `--apply`，只在目标缺失、备份和撤回目录仍与记录匹配时移动。首次恢复过程中若有其他程序创建了目标目录，请先检查保留的副本，不要强行覆盖。恢复、撤回和重新放回均不改变服务状态。恢复完成后，用 `--action decky-service-activate --apply` 验证此单元、启用并启动；若旧目录仍在，保留现有目录或用恢复演练查看，不要强行覆盖。两种安装都会为原生 Steam 创建本地调试标记，但迁移模式不会提前启动加载器。

更新时先停止工具箱 Decky 用户服务，再预览 `--action decky-service-update`，确认后加 `--apply`。它核验官方较新的稳定 Linux x86_64 加载器，只原子切换程序和收据，保留原启用状态；不启动服务、不改插件、设置和 Steam 调试标记。如果需要回退，保持服务停止，使用 `--action decky-service-rollback-update` 预览后明确确认。它不接管旧 root 或旧用户服务。卸载保留可核对的历史加载器备份；不处理官方 root 安装。

## 原版 Decky 图形插件

从上游下载 [Decky LSFG-VK v0.14.4](https://github.com/xXJSONDeruloXx/decky-lsfg-vk/releases/tag/v0.14.4) 或 [Decky-Framegen v0.17](https://github.com/xXJSONDeruloXx/Decky-Framegen/releases/tag/v0.17) 的原始 ZIP。停止 Decky，使用游戏页面的安装/更新选项，输入 `lsfg@/绝对路径.zip` 或 `framegen@/绝对路径.zip`。CLI 对应 `--action decky-vendor-install` 或 `decky-vendor-update`，默认预览。安装仅使用固定发布摘要和 ZIP 中经逐个校验的内置组件，不读取依赖链接、不运行插件、不启动服务。移出和恢复使用现有插件操作，目录名为 `Decky LSFG-VK`、`Decky-Framegen`。实机加载、游戏兼容性和插件内部操作单独验收；LSFG 功能可能还需用户拥有正版 Lossless Scaling。

Lossless Scaling 本体通过 [Steam 官方商店](https://store.steampowered.com/app/993090/Lossless_Scaling/)（应用 ID 993090）取得。游戏页面的 Lossless Scaling 选项可打开 Steam 的安装提示、启动或访问官方商店；工具箱不会购买、登录、重新打包或删除 Steam 游戏目录。CLI 的 `--action game-install lossless`、`--action game-launch lossless` 和 `--action game-guide lossless` 默认只预览。若使用 LSFG-VK 且 Steam 库中没有配套 DLL，可在 Steam 对该软件的属性页选择插件文档要求的 `lsfg-vk` 分支。工具箱可报告本地 Steam AppState 和 DLL 存在性，但不验证许可证、分支来源或运行效果；卸载在 Steam 库中完成。
