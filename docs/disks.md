# 互通盘与磁盘写入错误

在 x86_64 桌面版打开「系统优化 → 修复磁盘写入错误」或「系统优化 → 引导与双系统 → 修复互通盘」。能看到入口不等于已经识别到可处理的分区。建议先核对卷标、设备名、挂载模式和可用空间。写入错误也可能来自目录权限或空间不足。

## 互通盘的只读挂载与登记

NTFS 会话挂载用系统 UDisks2 与桌面授权，不需要 sudo。工具箱只允许按唯一 UUID 挂载未配置、未挂载的分区，使用只读、不恢复、禁执行的参数；不支持这些参数时不会改用较宽松的挂载。卸载前复核当前会话记录以及挂载 ID，不接管已有或后来替换的挂载，不强制卸载。只读一致性检查由 UDisks 执行，不等同于 Windows chkdsk 或修复。持久挂载另有明确授权入口：UDisks2 将单个带标记的只读按需挂载条目写入 fstab，事先保留私有备份，不会立即挂载或自动重启。撤销只移除原样条目，不覆盖整份配置；完成后由用户择时重启。草稿命令仍然只生成副本。

## 检查 NTFS 卷状态

在「系统优化 → 修复磁盘写入错误」中选择“检查 NTFS 脏标志”，或用 `steamos-toolbox --action ntfs-flags <16位UUID> --apply` 检查选定的未挂载分区。系统可能要求授权；工具只获取只读盘描述符，核对卷序号、分区末尾的备用引导扇区和两份卷记录后报告脏标志，不挂载、不修复、不写入分区，也不需要额外安装 ntfs-3g。当前只验证 512 字节逻辑扇区的 NTFS 3.1；遇到分区边界不匹配、备用引导扇区损坏或主/备信息不一致时，不给出判断。脏标志未设置并不代表 Windows 未休眠或可安全写入。若报告不一致或脏标志，先备份可读数据，再回到 Windows 确认正确卷后按 [Microsoft 的 CHKDSK 说明](https://learn.microsoft.com/windows-server/administration/windows-commands/chkdsk) 检查；本工具不执行或模拟 Windows 修复。

在工具箱本次会话已为该 UUID 临时只读挂载后，可选择“检查休眠标记”，或运行 `steamos-toolbox --action ntfs-hibernation <16位UUID>` 查看预览，再加 `--apply` 执行只读检查。它只读取同一已验证挂载根下 `hiberfil.sys` 的前四个字节，报告已识别的 `hibr` / `HIBR`。没有标记或未识别不等于可写；不检查或清除其他休眠数据、不修复，仍应先在 Windows 正常完全关机。

## 导出 Windows 数据卷修复脚本

**Windows 数据盘**。用 `--action ntfs-windows-recovery 'GPT-PARTUUID|NTFS-UUID'` 预览，确认导出时加 `--apply`。核对输出的 SHA-256 后在 Windows 审阅 `Check-DataVolume.ps1`。先恢复休眠的 Windows，备份数据，再用 Windows 管理员 PowerShell 运行。无参数时只核对唯一 GPT 数据分区和 NTFS 序列号。可单独用 `-Scan` 扫描。仅在关闭占用程序、确认可离线后才考虑 `-Repair`，还需输入完整序列号并确认 [Repair-Volume](https://learn.microsoft.com/en-us/powershell/module/storage/repair-volume?view=windowsserver2025-ps)。修复会使卷离线并写盘，无法由工具箱撤销。完成后完整关闭 Windows。SteamOS 不运行脚本、不写入目标分区、不删除休眠文件。

## NTFS 镜像引导扇区演练

图形界面在「系统优化 → 修复磁盘写入错误」下提供四个「镜像副本」操作，分别对应主扇区或备份扇区的标记被清零、整个扇区被清零。此时不选择设备，而是输入原分区的 16 位 NTFS UUID 与用户拥有的普通 `.img` 分区镜像绝对路径（不超过 2 GiB）。按「修复副本…」核对并确认后，结果目录中会生成新的 `image-copy.img` 和带源、目标 SHA-512 的记录。源文件和实际磁盘保持不变。此流程不验证休眠，不解锁 Windows 卷，不能直接修复在线磁盘或游戏库写入故障。

如果有已知非休眠、可丢弃的 NTFS 分区镜像，可以预览 `./steamos-toolbox --action ntfs-image-boot-rehearse 'NTFS-UUID|/绝对路径/image.img'`。必须提供该分区的真实十六进制 UUID。确认后加 `--apply`，仅当 512 字节主扇区的结尾恰好清零、其他字节与完整备份扇区一致且两份卷标志均为零时，才在私有目录生成只修改这两个字节的新镜像和 SHA-512 记录。仅支持不超过 2 GiB 的分区普通文件，不接受整盘或块设备，不会改源文件或挂载。工具不会确认 Windows 是否休眠、不能修复文件或替代 chkdsk，也不能用来判断是否能安全写入磁盘。镜像含有分区内的数据，不要分享。

可通过 `--inspect advanced` 查看 NTFS 的两个标识。对匹配且未挂载的 GPT Microsoft Basic Data NTFS 分区，可用「备份引导扇区」或 `--action ntfs-boot-capture 'GPT-PARTUUID|NTFS-UUID'` 预检；明确执行后，UDisks 可能要求授权。只读打开后只保存分区首尾各 512 字节及其 SHA-256 收据到本人私有目录，不读目录或用户文件，不修改分区。首尾几何和标识必须一致，或有一份完整、一份属于受支持的清零形态。它不是磁盘镜像，不修复卷、不判断 Windows 休眠、也不证明可安全写入。

如果清零的是分区镜像最后一个 512 字节扇区的引导签名，而主引导扇区完整，则改用 `--action ntfs-image-backup-boot-rehearse 'NTFS-UUID|/绝对路径/image.img'`。只当两个扇区其余 510 字节相同、分区边界和 UUID 均吻合、两份卷状态为零时，才允许加 `--apply` 在私有副本恢复最后两字节。两个签名都缺失、选错扇区或其他内容不同都会拒绝。它仍不能判断休眠或修复实际分区。
如果是单个完整扇区（512 字节）全部清零，可改用 `ntfs-image-zeroed-primary-rehearse` 或 `ntfs-image-zeroed-backup-rehearse`。用相同的 UUID 和镜像参数预览，加 `--apply` 才会从完好的另一份扇区重建私有副本。两份卷记录必须独立验证且均无异常标志；部分覆盖、两个扇区均损坏、UUID 或边界不匹配一律拒绝。新副本附带改写范围以及源、输出的 SHA-512；不写原文件、不写真实磁盘，也不判断休眠。
