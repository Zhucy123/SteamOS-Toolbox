# 软件安装、更新与网络工具

## Flatpak 安装、搜索与快捷方式

软件库可直接多选并预览安装，已安装页可按范围批量卸载。软件库安装先查询所选范围的 Flathub 稳定版清单，只在首选 ID 不存在时选择同一软件的其他 ID，每种软件只选一个。不会把 Chromium 当成 Chrome 的替代品，也不会在网络或安装失败后擅自改装。Fcitx 5 的中文附加包与主包一起核验并安装。CLI `install` 仍只使用明确指定的 ID，`catalog-install` 使用软件库规则。

联网搜索明确触发，按所选范围读取 Flathub 稳定版，搜索不会安装应用。结果行的预览只会安装所示的确切 ID。已装应用可另外预览并在当前用户的 XDG 桌面目录创建快捷方式，系统范围也只写当前用户的桌面。仅支持 HOME 下真实且存在的目录，不覆盖已有文件，不复制第三方启动命令。

## 远程桌面与 AskLink

远程工具支持当前用户的 [AnyDesk Flatpak](https://flathub.org/apps/com.anydesk.Anydesk) 和 KRDC。命令为 `--action anydesk-install`、`anydesk-update`、`anydesk-launch`、`anydesk-remove`，KRDC 使用 `krdc-` 前缀。安装与更新要求官方 Flathub 的 x86_64 稳定分支。启动时不传入连接目标。卸载保留设置和共享运行库。

旧工具箱安装的 AnyDesk 用户便携版，可在远程工具菜单确认后原样移出或恢复。先退出 AnyDesk；仅当原目录、旧桌面快捷方式和命令链接形状一致时才移出，不运行或删除程序文件，不覆盖其他安装。快捷方式与命令链接本身不修改，移出期间会暂时失效。Flatpak、系统包、个人设置不受影响。旧便携版由单独入口管理。远程工具也可单独暂存 AskLink 4.4.2.6 的 x86_64 官方程序和资源（由工具箱核对固定下载的 SHA-256，不是厂商签名）。暂存不使用包管理器或提权，不改系统、不创建服务或自启，不会打开应用。运行所需的音频和 X11 库及 SteamOS 兼容性尚待实机确认。若厂商下载在当前网络不可用，先从官方站点取得固定版本的 DEB，再用 `--action asklink-stage /绝对路径/AskLink-4.4.2.6-x86_64.deb --apply` 离线暂存；两条路径验证同一 SHA-256。

在「软件安装 → AskLink 远程」选择 **下载并安装 AskLink**，核对后确认即可安装当前用户的程序文件和应用菜单入口，不用先暂存。只支持默认的用户数据目录。安装成功会校验程序、资源和菜单入口，不代表已在这台机器上运行或连通过。不会执行 DEB 内的安装脚本，也不修改旧版 /opt 安装、服务、自启项或个人配置。

退出客户端后，**卸载 AskLink（可恢复）** 会撤下工具箱创建的菜单，并把程序移到保留目录，不释放空间。选择 **离线恢复安装 AskLink** 可同时恢复程序和菜单。若只需释放已移出程序占用的空间，另选 **永久删除 AskLink 程序文件**。核验不通过或存在其他同名文件时，工具箱会拒绝操作；请先检查现有文件，不要反复安装。

以下命令默认只显示计划，确认后追加 `--apply`。前两行是二选一的安装方式；离线包也必须匹配同一版本和 SHA-256。

```sh
./steamos-toolbox --action asklink-setup
./steamos-toolbox --action asklink-setup /绝对路径/AskLink-4.4.2.6-x86_64.deb
./steamos-toolbox --action asklink-uninstall
./steamos-toolbox --action asklink-reinstall
```

如果想分步管理，仍可单独操作暂存文件。发现目录只表示存在，请先退出应用，再选择校验、移出或恢复。

```sh
./steamos-toolbox --inspect manage
./steamos-toolbox --action asklink-verify
./steamos-toolbox --action asklink-park
./steamos-toolbox --action asklink-restore
```

暂存后用 `--action asklink-install` 在默认的用户应用菜单登记入口。通过 `asklink-launch` 启动前会复核文件，直接点击桌面菜单会由系统启动应用。退出应用后用 `asklink-remove` 撤下原样菜单，再选择移出或 `asklink-purge`。后者永久删除经核验的程序文件，保留个人设置。以上命令默认预览，确认执行才加 `--apply`。不自动启动远程连接。

程序目录管理仅处理 `~/.local/share/steamos-toolbox/` 下的 `asklink-4.4.2.6` 与 `.asklink-4.4.2.6-parked`。校验对两种状态都有效。它逐项核对文件名、权限、归属、来源记录和三份程序资源的固定 SHA-256。链接、额外文件、改动或两处并存会阻止移动。移出后禁止重复暂存，恢复时不覆盖任何目标。移动保留全部文件，不释放空间，不停止后台进程，不接触应用的个人设置，也不代表应用已卸载。

## 连接远程桌面：KDE KRDC

用 [KDE KRDC](https://apps.kde.org/krdc/) 可以从 SteamOS 桌面连接已有的 RDP 或 VNC 服务。在工具箱的 **安装 KRDC 客户端** 预览并确认，或运行 `--action krdc-install --apply`，从[官方 Flathub 条目](https://flathub.org/apps/org.kde.krdc)为当前用户安装 x86-64 稳定版。可能一并下载 KDE 运行库。工具箱要求使用官方 Flathub 地址并开启 GPG 校验；如使用了镜像源，可先显式切回官方源。之后用 **打开 KRDC 客户端**（`--action krdc-launch --apply`），在 KRDC 中自行选择有权连接的机器。用 `--action krdc-remove --apply` 卸载该应用，保留书签、设置和运行库。

这是向外连接的客户端，不是 AnyDesk/ToDesk 的中继或被控端替代品；不会让别人控制这台 SteamOS 设备。工具箱不会传入主机、凭据或连接文件，不会安装远控服务、改防火墙或绕过认证。SteamOS 的 Wayland/X11 实际连线仍需设备验收。

## Watt Toolkit

「网络工具 → Watt Toolkit」的安装入口使用 [官方 Linux x86_64 Native AOT 包](https://github.com/BeyondDimension/SteamTools/releases/tag/3.4.0)。也可用 `--action watt-install /绝对路径/官方归档.tgz` 预览离线安装，仍校验同一官方摘要。安装只把校验通过的程序文件放进用户私有目录，不运行包内安装脚本，不自动启动。移出和恢复只处理工具箱自己的安装，不覆盖其他版本，不删除设置。打开客户端需当前桌面会话；客户端不是沙盒，工具箱不会替你开代理或安装证书。

安装后可在同一菜单选择 **创建 Watt Toolkit 桌面快捷方式**（命令行：`--action watt-desktop-shortcut --apply`）。先校验安装文件，在当前用户的 XDG 桌面创建独立入口，不覆盖旧版图标。点击时会通过工具箱再次核验并启动客户端，请保留工具箱程序的位置。程序移出期间需先恢复，快捷方式才能启动应用。**移除 Watt Toolkit 桌面快捷方式**（`--action watt-desktop-remove --apply`）仅删除仍与本工具箱匹配的入口，不卸载程序、不清除设置。

**旧版 Watt Toolkit 证书清理**

`--inspect watt-legacy-anchor` 只读报告旧版固定的本地 PEM 与 SteamOS 系统锚点文件的**原始字节 SHA-256**。这不是证书 DER 指纹，也不能证明证书来源或当前信任状态。若你已经独立确认要撤下的确切旧文件，可预览 `steamos-toolbox-admin watt-legacy-anchor park FILE_SHA256`，再由管理员加 `--apply`。只会把固定锚点原样移到同一文件系统、信任来源目录以外的私有归档，不覆盖同名文件，不动 hosts 或其他证书，不会增加信任。

归档**不等于立即取消系统信任**：旧安装留下的 p11-kit 副本、已经生成的 CA 包以及浏览器独立证书库可能仍然信任该证书，请用相应系统工具单独核验；[Arch 的信任库文档](https://man.archlinux.org/man/update-ca-trust.8)说明了来源目录和生成包的区别。可记录盘点同时输出的证书 DER SHA-256，用 `--check-watt-legacy-trust DER_SHA256` 只读核对 SteamOS 已生成的 TLS PEM 包。0 条匹配仅代表在该文件中未发现，不代表完全取消信任；文件缺失或格式无效会报告未知。工具箱不会自动重建信任包或重装该证书。

## 第三方工具：官方支持入口

在「软件安装」或「网络工具」找到相应厂商的指南入口，预览将打开的网址和已知限制，确认后才交给默认浏览器。命令行同样可用，例如 `./steamos-toolbox --action vendor-guide anydesk`；确认打开时加 `--apply`。工具箱不下载安装、不发起远程会话，也不修改系统。厂商说支持 Linux、Arch 或 Steam Deck，不代表所有 SteamOS 设备都能使用。

| 工具 | 官方页面与已知范围 |
|---|---|
| AnyDesk | [平台支持](https://support.anydesk.com/supported-operating-systems)未列出 SteamOS；Wayland 只能主动连出，接受连入需要 Xorg。 |
| ToDesk | [Linux 下载说明](https://docs.todesk.com/linux.html)包含 Arch 选项和系统服务说明，未验证 SteamOS 安装。 |
| AskLink | [个人版下载](https://www.asklink.com/download/personal)列出 Linux；SteamOS 安装、被控、卸载未验证。 |
| 网易 UU | [主机加速官网](https://uu.163.com/console/)；未验证掌机本地安装包或非 Deck 设备。 |
| 迅游 | [官方下载](https://www.xunyou.com/download.shtml)；未验证旧 Steam Deck 插件仍受支持。 |
| 奇游联机宝 | [主机支持说明](https://www.qiyou.cn/main/ljb-overview)列出 Steam Deck 插件及外部路由器、加速盒方案，未验证本地安装。 |
| ToMoon | [上游项目](https://github.com/YukiCoco/ToMoon)；未验证运行权限、网络改动和回退，不由工具箱安装或更新。 |

## Steam Hosts 清理（可撤销）

可从[桌面系统操作](desktop.md#桌面系统操作)核对并授权清理或恢复。桌面只调用下列已部署的助手操作，不直接写系统文件。也可以先用普通工具导出草稿，或运行 `steamos-toolbox-admin hosts clean` 看操作计划。只有显式以管理员身份执行 `steamos-toolbox-admin hosts clean --apply` 才会改动 `/etc/hosts`。只移除旧工具指定的 Steam 别名；不添加映射、保留其他别名和注释、不清 DNS 缓存。

`steamos-toolbox-admin hosts rollback --apply` 只在当前文件仍与工具保存的结果完全相同时，才还原原文件。事务文件仅管理员可读，保留一组原始/清理状态；不吸收之后的外部编辑，也不处理链接、容器绑定的 hosts、含扩展属性的文件或只读文件系统。
