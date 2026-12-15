# ZRAM 与 Swap

## 桌面操作

在「系统优化 → 调整虚拟内存」选择类别和操作，再点「核对并应用」。确认后使用[独立部署的系统助手与桌面授权](desktop.md#桌面系统操作)。磁盘容量仅提供 1、2、16 GiB，不支持旧版 4、8、32 GiB 或自定义容量；ZRAM 采用半数内存及 2、4 GiB 上限，不是固定容量。下方的导出草稿、暂停和恢复是独立操作，不替代开机配置。内存菜单不自动重启、不停止正在运行的 Swap、不安装内核组件。

- **ZRAM**：已有受管的 zram0 选「设置已有的 zram0」，没有配置且系统已有生成器时选「首次配置 zram0」。核对方案上限。可撤销并保留一份备份，再从工具箱备份恢复。
- **磁盘 Swap**：按实际文件系统选 ext4、专用 Btrfs 卷或已挂载的 Btrfs 子卷，选 1、2 或 16 GiB。第一步完整创建文件，第二步单独选择「登记开机启用」并再次确认。撤销只移除启动登记，不删除文件，不释放占用空间。Btrfs 所需的预挂载与持久登记请参阅下文。
- **Cryo**：核对五项 VM 参数和风险后保存，或只撤销尚未被修改的本工具配置。
- **重置**：先检查三项，再按顺序撤销本工具的 Swap 启动登记、ZRAM 配置、Cryo 参数。不是单一原子操作；若中途停止，请先核对已完成的项目。

## 会话操作与下次启动配置

ZRAM 会话操作只针对由系统生成、未改动的相应交换单元，不创建交换区、不改启动配置。暂停要求该设备完全未使用，且可用内存不少于 512 MiB 或总内存的 10%（取较高者）。权限不足会直接拒绝，避免在检查后等待授权而使判断过时。恢复仅接受本次会话由工具箱暂停的同一单元。系统或内存状态变化时不会自动重试。

发行包另带独立的 `steamos-toolbox-admin`。运行 `./steamos-toolbox-admin zram set conservative` 或 `zram set balanced` 可普通用户预览。只有在管理员明确以已核验的管理员程序添加 `--apply` 时，才会为已有的 zram-generator 管理的 `zram0` 安装固定配置；大小上限分别取半数物理内存与 2 GiB 或 4 GiB 的较小值。不覆盖第三方配置，不改压缩算法或交换优先级，不重载、不停止交换、不自动重启。管理员用同一程序的 `zram rollback --apply` 将本工具未改动的选项移出；`zram restore --apply` 恢复该副本。有竞争配置或外部修改就拒绝。请勿以管理员身份启动桌面程序。

## 初次配置 ZRAM

系统已有发行版提供的 zram-generator、且没有其他 ZRAM 配置或已初始化设备时（内核预建但初始化状态和容量均为零的单个 zram0 不算已使用），可用 `steamos-toolbox-admin zram bootstrap conservative|balanced` 查看计划。只在助手获得管理员权限并传入 `--apply` 时写入用于未来启动的配置：分别以 2 GiB 或 4 GiB 为上限，且不超过总内存的一半。不安装系统包、不加载模块、不改变当前交换空间。已有 ZRAM 的系统仍用 `zram set`；如遇其他生成器配置、服务、掩码或内核参数则拒绝。

优先使用发行版的 [zram-generator](https://github.com/systemd/zram-generator) 与配套单元。若两者均缺失、无冲突配置或活动设备，可预览管理员助手的 `zram install-generator`。此离线选项限 x86_64 SteamOS、glibc 2.39 及以上。执行时标准输入只接受从已验证签名的 [Arch 1.2.1-1 归档](https://archive.archlinux.org/packages/z/zram-generator/zram-generator-1.2.1-1-x86_64.pkg.tar.zst) 提取的 `usr/lib/systemd/system-generators/zram-generator`，SHA-256 为 `ec52309aa99a2cf7f428a1ee8d043d49ab50009a9a30c1ff52d25cd25c3dd316`。只在 `/etc/systemd` 下安装生成器及固定服务单元。配置需另行执行 `zram bootstrap`。撤销配置并确认无活动设备后，才可用 `zram remove-generator` 移除工具箱组件。系统更新后若发行版新增组件，请先核对重叠配置。

## 磁盘 Swap 与 Btrfs

磁盘 Swap 文件分两步：`steamos-toolbox-admin swap prepare 1g`（或 `2g`）和 `steamos-toolbox-admin swap arm`，均先预览，实际执行需管理员身份及 `--apply`。仅支持已可写的 ext4：完整写入分配空间并核验交换文件标记，至少保留 1 GiB 或 5% 文件系统空间，取较大值。第二步才登记单独的 systemd 交换单元，供下次启动使用，不改 fstab，不立即启用或重启。`swap rollback --apply` 仅移除工具箱的启动登记，保留数据和同一次启动已启用的交换区；之后仍可登记。普通 prepare 不接受 Btrfs，不会自动更改卷设置。不要把 Swap 文件复制或共享，内容可能含有内存数据。

专用 Btrfs：`steamos-toolbox-admin swap prepare-btrfs 1g`（或 `2g`）需要预先把单设备、空的 Btrfs 顶层卷单独挂载到 `/var/lib/steamos_toolbox`（挂载根目录需由 root 拥有且权限为 0700）。需要系统自带 btrfs-progs 6.1 或更新版本。工具不分区、不格式化、不挂载；使用官方换页文件创建和映射检查，保留空间，之后仍要单独使用 `swap arm`，启动机器前应确保该卷能持久挂载。不要把交换文件直接写入共享系统子卷或有其他数据的子卷；活跃交换文件会影响 Btrfs 的 scrub、balance 和快照。工具不启用休眠，也不会在当前会话启用交换。

已由管理员明确挂载单设备 Btrfs 顶层（ID 5）到固定路径 `/var/lib/steamos_toolbox_btrfs_top` 时，可用 `steamos-toolbox-admin swap init-btrfs-subvolume BTRFS_UUID` 预览。加 `--apply` 后仅建立私有空子卷并输出供复核的挂载条目，不修改 fstab、挂载或激活 Swap。没有覆盖同名目录或子卷的模式。

共享 Btrfs 卷可单独使用已存在的顶层 `/@steamos-toolbox-swap` 子卷。管理员首次把该子卷挂到 `/var/lib/steamos_toolbox`（root、0700）后，可预览并显式运行 `swap register-btrfs-mount BTRFS_UUID --apply`，写入绑定文件系统 UUID 与子卷数字 ID 的固定 systemd 挂载单元，不独立启用、不修改 fstab；也可以继续使用唯一且匹配的 fstab 条目。然后使用 `swap prepare-btrfs-subvolume 1g` 和单独的开机登记。撤销时先用 `swap rollback --apply` 撤销下次启动 Swap，再用 `swap rollback-btrfs-mount BTRFS_UUID --apply` 在同一子卷仍明确挂载时仅移除未修改的挂载单元，不卸载当前挂载或删除文件。程序拒绝快照、接收子卷、挂错路径、多设备和重叠配置；准备阶段不创建或删除子卷，不修改 fstab，不启动当前 Swap。之后单独核验并登记下次启动，也可撤销登记。不要把独立 Swap 子卷纳入快照。

## CryoByte 风格内存参数

`steamos-toolbox-admin cryo-memory stage --print-config` 列出旧版方案的五个 VM 参数。若确定要使用，管理员可执行 `cryo-memory stage --apply`，只为下次启动新增一个可撤销的配置文件，不加载参数、不停用 ZRAM、不替换活动交换区。检测到较晚生效的本地覆盖或以字节指定的脏页阈值会拒绝；`cryo-memory rollback --apply` 只删除未被编辑的工具箱文件。较高的脏页比例会让待写磁盘数据停留更久，不能当作每台机器的默认推荐。需要旧方案的 16 GiB 容量时，`swap prepare 16g` 或独立卷上的 `swap prepare-btrfs 16g` 分开预览、应用、登记，仍不替换原有交换区。

要一次撤销本工具箱写入的下次启动内存设置，先运行 `steamos-toolbox-admin memory reset-next-boot` 检查，确认后才以管理员运行 `steamos-toolbox-admin memory reset-next-boot --apply`。它先核验三项，再移除本工具箱的磁盘 Swap 启动链接、留存原样 ZRAM 配置、移除未被编辑的固定 Cryo 参数。不删除 Swap 文件、单元或外部配置，不停用正在使用的 Swap，也不改内核值、重载服务或触发重启。发现陌生内容或不明备份时整组在开始前拒绝；写入阶段各项分别核验，若中途出错会报告已完成部分并停下，修正后可再运行。这不是旧版对所有活动交换区的强制清理。
