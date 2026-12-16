# SteamOS Toolbox · 经典版

经典版专门还原 [Steam Deck 工具箱 v2.2.3](https://github.com/Zhucy123/steamdeck_toolbox/blob/2bc3e2d20f17ad4603fdf8f309124cd237a64639/steamdeck_gui.py) 的桌面体验。启动后显示旧版 GTK 3 界面，不是主线 Slint 首页。主窗口、分类树、图标、主题、双语文本和四个管理器的界面来自旧版源代码。右上角可切换语言、主题或搜索功能。选择功能会打开独立窗口；再次点击同一项会回到已打开的窗口。

这是 **兼容测试版**，不是 v2.2.3 的原样打包，也不是一次纯 Rust 界面重写。标题中的 v2.2.3 和更新日志指界面来源。实际作业由 SteamOS Toolbox 0.2.0-beta.119 的 Rust 模块处理。通用任务窗保留原窗口框架，内部改成选项、预览、结果与复制输出，不再嵌入旧版 Bash 终端。主线与旧版的设置文件均不覆盖。

## 启动

1. 在 SteamOS 桌面模式下，将压缩包和同名 `.sha256` 文件放在同一目录，核对校验值后解压。请完整保留解压目录（尤其是 `_internal/`），不要只拷贝一个可执行文件。
2. 用普通用户双击目录里的 **steamos-toolbox**，或在终端按下列命令运行。不要用 root 启动图形界面。
3. 可先运行 `./steamos-toolbox --self-test`。该命令需要图形会话，使用模拟双系统数据打开各个窗口并调用一次真实的本地操作预览，不安装软件、不改写系统。

```sh
sha256sum -c SteamOS-Toolbox-Classic-x86_64.tar.gz.sha256
tar -xzf SteamOS-Toolbox-Classic-x86_64.tar.gz
cd SteamOS-Toolbox-Classic
sha256sum --quiet --strict -c SHA256SUMS
./steamos-toolbox
```

随包带 Python、PyGObject、GTK 3 和 Rust 后端；不要求用户另外安装 Python、pip 或 VTE。仍需兼容的 Linux 桌面、系统字体和对应功能所需的宿主工具。本次 x86_64 Linux 构建所带程序/库最高引用 GLIBC_2.39；旧系统需在兼容环境重新构建。界面偏好单独保存在 `~/.config/steamos-toolbox-classic/config.json`。校验和用于检测传输损坏，不能取代可信发布签名。

## 42 个入口的真实范围

原版 7 个分类中，“支持和维护”和“更新日志”是信息页，其余 5 类共 **40 个常规入口**。检测到 Windows 启动文件或固件项后额外显示“修复引导”和“修复共享磁盘”，合计 **42 个**。仅有 NTFS 分区不当作双系统。下表按功能入口计数，不按命令数计数。

| 分类 | 入口 | 数量 | 当前点击后能做什么 |
| --- | --- | ---: | --- |
| 系统优化 | 切换软件源 | 1 | 当前用户或系统范围的 Flathub、USTC 各线路、CERNET；可添加官方源 |
| | 调整虚拟内存、清理 hosts | 2 | 可导出草稿；有管理员助手时可设置或撤销下次启动的 ZRAM 配置、清理或回滚旧版 Steam 映射。不创建磁盘交换分区 |
| | 摇杆、扳机校准 | 2 | 在兼容设备上交给系统校准工具，需相应硬件与终端 |
| | Steam 缓存管理 | 1 | 原管理器按游戏和库选择 Shader 缓存或 Proton 前缀，移出备份或还原。不直接清空存档，移出不等于释放空间 |
| | Proton 管理 | 1 | 原生 Steam 的 GE、CachyOS SLR、DW 版本选择、安装、移除；只移除已托管的版本，使用官方源 |
| | Steam、Gamescope 紧急重置 | 2 | 退出应用后逐目录移到同级 `.classic-backup`，可还原，不覆盖已存在的目标；可能需要重新登录 |
| | 修复磁盘写入错误、双系统共享磁盘 | 2 | **仅导出** Windows 恢复工具或只读挂载草稿，不自动修改分区、挂载表或运行导出的工具 |
| | Clover 安装/重装 | 1 | **仅暂存和演练**：选定压缩包、校验、准备虚拟机演练目录，不写真实 EFI |
| | 双系统修复引导 | 1 | **只读**：检查 Clover 和拟议的启动顺序，不写固件 |
| 插件相关 | Decky 商店安装、卸载 | 2 | 受管用户版：安装后保持停止，启用、更新、移除另选；非系统级 loader |
| | ToMoon、Freedeck、LSFG-VK、Framegen、CheatDeck 各安装/更新与卸载 | 10 | 读取官方商店中名称匹配、无 root 要求且有可核验版本的插件；没有匹配项时明确提示。LSFG-VK、Framegen 另可选受支持的 ZIP。仅移出或还原受管插件 |
| 软件安装 | AnyDesk、AskLink | 2 | 用户级 Flatpak 安装；AskLink 使用已固定版本的暂存、核验、安装流程，不自动开启远控 |
| | ToDesk 安装 | 1 | **仅打开官方说明** |
| | 软件库 | 1 | 原管理器 37 项目录、在线查找、过滤已安装软件、批量安装、用户与系统范围 |
| | 小黄鸭 | 1 | 交给 Steam 安装或启动 Lossless Scaling，需已有使用权限 |
| | 第三方平台安装、卸载 | 2 | Epic、Ubisoft、Battle.net 的受管安装、移出与还原，依赖宿主 Wine |
| 网络工具 | UU、迅游、奇游 | 3 | **仅打开官方说明** |
| | Watt Toolkit 安装、卸载 | 2 | 校验安装，移出或还原受管目录 |
| | Watt 证书 | 1 | **只读**：检查旧证书，不写入系统信任库 |
| 更新和卸载软件 | 更新应用、AnyDesk 卸载、其他软件卸载 | 3 | Flatpak 更新、AnyDesk 移除及管理器勾选卸载，不删除用户数据 |
| | ToDesk 卸载 | 1 | **仅打开官方说明** |

合计 **32 个接入操作或官方应用交接的入口**（含四个独立管理器）、**5 个官方说明、3 个导出/演练、2 个只读**。并非全部旧脚本行为都已复现。具体选项见 `classic/routes.py`。操作是否可执行还取决于设备、上游资源、插件版本、系统工具、网络与授权情况。

## 授权方式

通用任务先预览再确认；改变选择或输入后须重新预览。Flatpak 管理器沿用勾选后按安装/卸载按钮的方式，系统范围的权限由 Flatpak 自身处理。工具箱没有密码输入框，不收集、记录或转发管理员密码，也不会把下载目录中的可执行文件直接提权。

仅 8 个固定系统设置（ZRAM 两档的设置/首次设置、撤销、恢复，以及旧 Steam hosts 映射的清理和回滚）使用可选的独立助手。需要 SteamOS、桌面 PolicyKit 认证代理，以及管理员核验并预装的普通可执行文件：

```text
/var/lib/steamos-toolbox-classic/steamos-toolbox-classic-admin
```

管理员应从可信来源核对或自行编译助手，使用 root 属主、0755 权限，将它放在上述受保护路径；各级目录不得为符号链接，不得允许组或其他人写入，无需设置 setuid。程序只通过固定的系统 pkexec 请求相应动作。没有助手或用户取消时显示错误，不回退到终端索取密码。普通功能无需安装此助手。安装包不自动向系统目录写入任何文件。

## 从兼容分支构建

在仓库根目录、准备好 Rust stable、Cargo、Python 3、系统 GTK 3 和 PyGObject（含 Gtk/Gdk typelibs）、Adwaita 与 hicolor 图标的 Linux 构建机上运行。以下示例使用 Debian 系统解释器；打包工具只用于构建：

```sh
/usr/bin/python3 -m venv --system-site-packages .venv-classic
. .venv-classic/bin/activate
python -m pip install -r classic/requirements-build.txt
bash ci/build-classic.sh
```

默认输出到 `dist/classic/`，不会覆盖已有包。重复构建请指定新目录，例如 `CLASSIC_OUTPUT="$PWD/dist/classic-v2" bash ci/build-classic.sh`。若已有下列版本的源文件，可用 `bash ci/build-classic.sh /path/to/steamdeck_gui.py` 替代下载；Cargo 和构建依赖仍需可用。

界面原文件固定于 `2bc3e2d20f17ad4603fdf8f309124cd237a64639`，SHA-256 为 `396788b72f6ddd901a2196e3501d604f937d2b274b530cef4e6b91e71bd6b139`。构建器先校验摘要，再提取已审阅的 UI 部分并作语法检查，不直接导入或执行原脚本。Rust 构建沿用仓库锁文件和 release 配置；PyInstaller 以目录形式封装 GTK。更新源版本时必须重新审核提取边界。原界面和本分支遵循仓库的木兰宽松许可证第 2 版；随包的第三方许可见 `notices/`。

## 验证与实机边界

- 在构建环境安装 Xvfb 和 xauth 后，用 `bash ci/test-classic.sh` 运行回归，也可附上同版本的原文件路径。
- 当前测试覆盖：7 个分类 × 13 套主题 × 2 种语言、40/42 个入口切换、图标与搜索、97 个通用操作选择的中英 194 份 Rust 预览、模拟确认与授权取消、Flatpak 勾选与搜索、6 种 Proton 和 4 种缓存流程。模拟执行不代表真实安装成功。
- 真机仍需验收：KDE 下的字体和缩放、X11/Wayland、外接库与双系统识别、系统认证窗口、持久设置回滚、硬件校准及联网软件/插件安装。云端构建没有操作用户设备、真实磁盘、固件或服务。
