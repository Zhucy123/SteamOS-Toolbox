# Clover 与 EFI

## 桌面操作

在「系统优化 → 引导与双系统 → EFI 引导」或独立 Clover 窗口选择操作。输入备份或记录编号时，用上次成功结果路径**最后一段的完整目录名**，不是整个路径，也不要输入示例里的 ID。

1. 「EFI 备份」读取已经挂载的 VFAT。写入前用「完整 EFI 文件备份」取得 `esp-files-…`，并核对目标。恢复到新目录不会恢复到启动分区。
2. 「官方文件」仅处理固定版本 ZIP。准备整套候选得到 `clover-vendor-…`，保存单个引导文件得到 `clover-release-…`；提取文件与准备候选均不等于安装。
3. 「FAT32 镜像」可只读采集未挂载的 GPT EFI 分区，或导入、校验和复制已有镜像。镜像恢复的输出是私有文件，不会写回分区，也不能代替写入操作所要求的文件备份。
4. 点击「安装或撤销…」进入 Clover 页面。按用途选择「Clover 文件安装」「次要 EFI 分区」或「主 EFI 分区」。只可选择重新检测到的目标；没有可验证的可写挂载点时，界面说明原因，不自动挂载、改权限或请求管理员写盘。主分区还要求核对并重输 PARTUUID。
5. 对照目标、备份与来源，勾选「确认写入 EFI」，再按「核对 EFI 改动」。核对页仍可取消；最后确认才交给执行器，重新检查文件与挂载状态。保留成功结果中的记录目录名，撤销时使用对应记录。不要把安装文件成功当作实机启动成功。

## 验证范围

本轮验证了临时普通文件上的镜像导入、校验、重建、篡改拒绝和桌面表单的确认边界；**未连接 Steam Deck 固件，未改真实 EFI 或启动项，未验证实机重启**。权限、固件证据或备份条件不满足时会拒绝执行。

**主 EFI 上的 Clover**。仅在备有独立恢复介质的可丢弃测试系统上使用。预览 `--action clover-primary-reinstall '/esp|GPT-PARTUUID|clover-vendor-ID|esp-files-ID'`，回退预览 `--action clover-primary-rollback '/esp|GPT-PARTUUID|clover-primary-ID'`。要求当前直接从目标分区首位 SteamOS 启动项启动、没有 BootNext、Secure Boot 已关闭。重装要求匹配完整分区文件备份、原有受支持的官方加载器及固定 5176 手动菜单候选。只交换 `EFI/CLOVER`，保留旧目录及回退记录，不改启动顺序。回退复核分区、两个目录和其余文件。交换失败时先核对两份目录和记录，避免直接重启。断电仍有损坏文件系统的风险。

## 引导诊断与启动顺序

Windows 启动诊断会检查挂载的 EFI 分区和 UEFI 启动顺序。仅发现 NTFS 不算双系统。固件条目可能过期，检测也不证明 Windows 能启动。诊断仍可读取；不会自动挂载未访问的 EFI 分区。可直接运行包内 `clover-settings`，或运行 `steamos-toolbox --clover-settings` 打开独立配置页；单击独立页的「添加桌面快捷方式」并确认，可在当前用户的 XDG 桌面创建入口；也可用 `--action clover-settings-shortcut --apply`。只指向当前运行的工具箱程序，建议先把程序放在固定位置；已有同名文件不覆盖。创建快捷方式不需要 EFI 已挂载，不影响引导。图形页可导出带原始备份的超时、默认卷、主题和分辨率草稿。检测到已可写的 EFI 时，独立页会列出可选挂载点，并提供应用与撤销的预览。必须明确选择挂载点并确认，未确认不写 EFI。

图形页和 `--inspect clover` 只读列出 UEFI 当前启动项、一次性启动项和固件顺序。可解析的条目显示启用状态、实际引导文件分类及 GPT 分区 ID（如有）。标签不参与判断；此列表不测试能否启动，也不修改固件。

`steamos-toolbox --clover-order-plan /esp` 可只读生成顺序调整预览。它要求选择已挂载的标准 GPT EFI 分区、分区里有与上游 5176 完全一致的 Clover 文件，并且固件顺序里有唯一已启用、分区 ID 相同的 Clover 项。输出原顺序及仅将该项移到第一的建议；不改变一次性启动项，也没有应用选项。

单独的管理员入口 `steamos-toolbox-admin clover-order first /esp` 默认显示说明；仅当 Secure Boot 已明确关闭，并通过上述核验时，显式附加 `--apply` 才尝试改动现有 `BootOrder`。工具先写入仅管理员可读的恢复记录，回读确认，不改 `BootNext`、各启动项内容、EFI 文件或 Secure Boot。需要恢复时，在同一次系统启动中运行 `steamos-toolbox-admin clover-order rollback --apply`；若其他工具改过固件顺序或启动项，恢复中止。请先备份，避免与其他引导工具同时运行；功能仍需真实固件环境验收，不会为你重启。

## 备份与配置

Clover 备份从已挂载的标准 VFAT 路径只读复制整个 Clover 目录，保留驱动、主题及子目录，逐文件校验 SHA-512。恢复演练输出到用户私有目录；兼容旧版两个关键文件的备份。同一目录最多 4096 项，最多 256 MiB。不会复制其他引导程序或写入 EFI、固件启动顺序。

仅在 EFI 已经由当前普通用户可写时，可用命令行预览 `steamos-toolbox --action clover-settings-apply '/esp|clover-settings-实际草稿名'`。确认后加 `--apply`，只替换原内容仍匹配的 `config.plist`；不会提权、重挂载或改 NVRAM。撤销用 `clover-settings-rollback`，同样先预览，再加 `--apply`。只接受本次启动的同一挂载点且配置仍是本次草稿。请保留私有原件；断电或重启后不承诺自动回滚。

## EFI 分区文件备份和恢复演练

- `steamos-toolbox --action clover-esp-backup /esp --apply` 读取已挂载的 VFAT 根目录，将各厂商引导文件、其他文件和空目录备份到私有 `esp-files-…` 目录，并生成逐文件 SHA-512 清单。
- `--action clover-esp-rehearse esp-files-备份编号 --apply` 校验后，把文件重建到新的私有 `esp-rehearsal-…/ESP` 目录。
- `--action clover-esp-verify '/efi|esp-files-备份编号' --apply` 只读确认挂载目标的文件、目录及字节与备份一致，不接受额外文件。图形界面也支持这三个操作。

这是文件级备份，限制 4096 项、单文件 64 MiB、总量 256 MiB；超限、无法读取或校验不一致时不生成部分备份。不包含分区表、扇区、卷 ID、时间戳或 UEFI 启动变量，不会把文件写回 EFI，也不保证可引导。

## 原始 ESP 镜像演练

对另行取得的 FAT32 EFI **分区镜像文件**（不是整盘镜像），用 `--action esp-image-import /绝对路径/esp.img --apply` 保存到工具箱私有目录。工具核对主、备引导扇区的几何和精确大小（最多 2 GiB），并记录整个镜像的 SHA-512。随后 `--action esp-image-verify esp-image-ID --apply` 复核，或 `--action esp-image-rehearse esp-image-ID --apply` 还原成新的普通镜像文件。摘要用于发现改动，不证明镜像来源、文件系统无错误或能启动。工具不写入分区、不挂载和不改固件。

也可用 `--action esp-image-capture 'GPT-PARTUUID|FAT-UUID' --apply` 通过 UDisks 从一个明确的未挂载 GPT EFI 分区采集原始镜像。仅给予只读访问，并核对分区类型、系统录入和实际卷标识；如果当前已挂载，不会替你卸载。普通文件和实际块设备操作都把数据保存在当前用户的私有目录。原始镜像可能含删除文件残留，不应公开分享。该操作尚待 SteamOS 实机授权流程验收。

## Clover 官方引导文件准备

从 [Clover 官方 5176 发布页](https://github.com/CloverHackyColor/CloverBootloader/releases/tag/5176) 下载 `CLOVERX64.efi.zip`。用图形界面的 Clover 准备项，或运行 `steamos-toolbox --action clover-release-stage /完整路径/CLOVERX64.efi.zip --apply`。工具校验 ZIP 与其中唯一的 x86-64 UEFI 引导文件，将其保存到私有 `clover-release-…` 目录；`--action clover-release-verify clover-release-编号 --apply` 可重新校验。

若要查看发行包中的 x86-64 UEFI 驱动和主题，另行下载同一官方发布页的 `CloverV2-5176.zip`，运行 `steamos-toolbox --action clover-upstream-stage /完整路径/CloverV2-5176.zip --apply`。程序先校验整包 SHA-256，再把引导文件、UEFI 驱动（可选驱动仍在 `drivers/off/UEFI`）、主题和配置示例保存到私有 `clover-upstream-…/EFI/CLOVER`，并记录逐文件 SHA-256。不会生成实际启用的配置，也不提取回退引导、Legacy BIOS 内容、EFI Shell、macOS 安装脚本或 kext。此目录不是旧盘备份，不能作为整目录替换输入，不会写入 EFI 或固件。

如需替换次要 EFI 中现有的 Clover，可改用 `--action clover-upstream-candidate /完整路径/CloverV2-5176.zip --apply` 私有生成 `clover-vendor-编号`。候选使用全新菜单配置（不自动启动），不迁入旧设置、主题或自定义驱动。先做整个目标 EFI 的文件备份，再用 `--action clover-tree-replace '/esp|clover-vendor-编号|esp-files-编号'` 预览，确认接受配置变化后再加 `--apply`。仅限符合上文启动条件的次要 EFI；旧树留存供同次启动/挂载回滚，候选不用于在空分区首次安装。

不会运行引导文件、部署其他驱动或脚本、写入 EFI、修改 Secure Boot 或调整启动顺序。暂存成功不代表 Clover 已安装，也不代表实际设备可以引导。

## 保留旧版 Clover 菜单偏好

如果已有工具箱校验过的 `clover-BACKUP`，可预览 `--action clover-upstream-migrate '/绝对路径/CloverV2-5176.zip|clover-BACKUP'`。确认后加 `--apply` 只在私有目录生成候选：迁移官方归档里确实存在的主题，以及可识别的静态默认卷高亮。自动启动持续关闭；不复制旧倒计时、引导文件路径、驱动、自定义启动项或来路不明的主题。不认得的配置会拒绝。候选仍须走既有次要 EFI 替换和校验、回退流程；此命令本身不写 EFI 或 NVRAM。

默认不迁移显示模式。若已确认目标固件支持原显示模式，可选「迁移菜单和分辨率」或 `--action clover-upstream-migrate-display '/绝对路径/CloverV2-5176.zip|clover-BACKUP'`。此项额外读取备份中 `GUI/ScreenResolution`，必须是旧版使用的 `1280x800`、`1920x1080`、`1920x1200` 或 `2560x1600`。工具箱不按设备型号猜测固件支持情况。只改已有配置的显示模式时可在独立配置页选取，或预览 `--action clover-settings-draft 'clover-BACKUP|-|-|-|1920x1200'`。第五项省略或填 `-` 时保留原值。生成草稿不会改引导分区。

## Clover 虚拟机引导演练

用 `steamos-toolbox --action clover-release-rehearse clover-release-编号 --apply` 从未改动的官方暂存文件生成私有 `clover-vm-…` 目录。里面只有用于虚拟介质的回退文件、Clover 引导文件、禁用自动启动的最小配置及发布记录，不需要主系统安装 QEMU。请只将此树用于独立虚拟机的临时磁盘，不要覆盖真实 EFI 分区；验证虚拟菜单也不等于能启动真实 SteamOS 或 Windows。

## Clover 首次安装文件（CLI）

在已验证的官方暂存和准确匹配当前 EFI 分区的文件备份就绪后，可预览
`steamos-toolbox --action clover-install-new '/esp|clover-release-编号|esp-files-编号'`。
只有加 `--apply` 才会写入。要求当前 UEFI 明确报告 Secure Boot 已关闭、标准 VFAT 根挂载已可写、目标没有 `EFI/CLOVER`。不会替你关闭 Secure Boot、覆盖现有安装、写入回退文件、创建启动项或改变启动顺序。

同一次启动和挂载中，可用 `steamos-toolbox --action clover-install-rollback '/esp|clover-install-编号' --apply` 撤销此操作。只撤销与记录完全一致的安装；文件一旦被外部修改，不自动移除，也不会删除其他引导文件。此操作不等同于已能从实际机器启动 Clover。

## 次要 EFI 的候选安装

在 Clover 设置页，「准备官方整套文件」「迁移菜单偏好」可以生成候选；只在发现可写且具备独立 SteamOS 启动证据的次要 EFI 时才能选择目标、执行首次安装和撤回。先查看分区、候选与备份编号，再确认。

已有按官方 ZIP 生成的手动菜单候选和最新的整分区文件备份时，`--action clover-vendor-install-new '/esp|clover-vendor-ID|esp-files-ID'` 可预览次要 EFI 上的整套首次安装。只有当前 SteamOS 从另一 GPT 分区启动、是启动顺序首项、没有 BootNext、且 Secure Boot 可证实已关闭时，才能显式应用。仅新建缺失的 EFI/CLOVER，不改启动顺序、备用引导器或固件变量。以 `--action clover-vendor-install-park '/esp|clover-vinstall-ID'` 预览撤回；重挂载或重启后也须核对 GPT 与 FAT 标识、原厂候选和其他 EFI 文件，并重新验证独立 SteamOS 启动。拒绝移动改动后的目录，不删除移出的文件。不是主 EFI 重装或实机引导验证。

## 恢复缺失的 Clover 目录

如果当前 EFI 分区仍有其他有效引导目录，但 `EFI/CLOVER` 已丢失，可以用自己的 `clover-…` 文件备份恢复。先用 `--action clover-esp-backup /esp --apply` 保存当前分区内容，再预览 `--action clover-restore-missing '/esp|clover-ID|esp-files-ID'`。用实际挂载点和两个备份 ID 替换示例。确认选对分区后才加 `--apply`。目标必须是已可写、有明确 GPT 和 FAT 标识的 EFI 分区，安全启动处于关闭，且当前分区匹配刚备份的文件树。只接受带已核验官方 5175 或 5176 引导器的本机可信备份；目录里的其他自定义驱动和配置按备份校验，不是官方认证。已有目录（包括空目录）不会被覆盖。操作不修改其他引导目录、NVRAM 或启动顺序，也不写入原始磁盘镜像。保留两份备份。此次恢复会给出 `clover-restore-ID`，可在同一次启动和同一挂载中预览 `--action clover-restore-park '/esp|clover-restore-ID'`，再按需加 `--apply`。只有能识别且文件完全未改动的恢复副本才会被移到同一分区的 `EFI/.clover-restore-ID-parked`；不删除文件，也不修改启动项。此操作会暂时使 Clover 无法从原路径启动，有其他可用引导方式时才执行。不建议拿正在使用的 EFI 分区做试验。

## 替换次要 EFI 分区上的完整 Clover 目录

已安装 Clover 时，可用自己的完整 `clover-ID` 备份替换，也可使用下文从官方 ZIP 生成的固定候选。先备份当前分区，再用 `--action clover-tree-replace '/esp|clover-ID|esp-files-ID'` 预览。只允许已可写的次要 EFI 分区；当前必须通过另一 GPT 分区上的 SteamOS 启动项引导，该项要在 BootOrder 首位且不得有 BootNext，替换时安全启动需关闭。源和目标的加载器必须属于已核验的官方版本，其他自定义文件仅按备份校验。

确认后加 `--apply`，工具先写私有恢复记录，再保留旧目录并放置新目录，不改固件。FAT 上是两次移动而非一次原子替换。若程序在同次启动、同一挂载中被中断，或想恢复未改动的替换，用 `--action clover-tree-rollback '/esp|clover-tree-ID'` 预览并确认。旧目录和经过核验的替换目录都不删除。操作中断后不要重启，应先核对路径并恢复；断电、重启或重新挂载后不会自动恢复。请仅在有另一条有效启动路径的测试环境先验，不用于当前启动分区。

若已经重启或重新挂载，可用新版替换操作生成的记录，预览 `--action clover-tree-recover '/efi|clover-tree-ID'`；以实际标准挂载点替换 `/efi`，确认后加 `--apply`。只在仍能从另一 GPT 分区直接启动 SteamOS 且无 BootNext 时尝试；当前 GPT PARTUUID、FAT 卷标识、所有无关文件及保留的旧目录必须匹配记录，当前替换树或已移出的替换树也必须完整。缺旧记录、文件被修改或形态不明会拒绝，不修改其他引导目录、固件或原始扇区。自动化测试使用隔离镜像的两个挂载点；真实重启仍待实机验收。
