# 开发与验证

## 本地构建

在仓库根目录运行 `bash ci/build-local.sh`，然后打开 `./dist/steamos-toolbox`。脚本使用 Cargo 的 release 优化构建。首次编译依赖会多花一些时间，后续原地更新即可。主程序、`clover-settings` 和 `steamdeck-toolbox` 始终使用相同路径。已打开的窗口需要重新启动才能使用新构建。

## 工作区目录

| 目录 | 内容 |
| --- | --- |
| `src/` | Rust 后端、桌面交互和管理员助手 |
| `ui/` | Slint 组件、应用图标和界面字体 |
| `tests/` | CLI 集成测试和测试夹具 |
| `ci/` | 构建、验收、打包和交接脚本 |
| `docs/` | 按使用场景拆分的手册 |
| `dist/` | 当前本地程序及随附文档，由构建脚本原地更新 |
| `target/` | Cargo 构建缓存和本地临时输出 |

日志和测试截图如需暂存，放在 `target/` 下。提交前检查 `git status`。本地构建与发布归档会把各篇手册合并进离线 README，避免依赖网络或额外手册文件。

## 测试和持续集成

主分支的 `.github/workflows/check.yml` 仅声明 `workflow_dispatch`，保留原有七项作业和此前仅在推送时运行的测试。运行托管作业会消耗额度。日常开发在普通 Linux x86_64 测试账号使用 `bash ci/local-batch.sh`，它不调用 GitHub，不需要管理员权限。

本地批量脚本检查格式、命令行和 Slint 发布测试、临时打包、Decky 用户数据夹具和签名更新（临时密钥与本机 HTTPS）。需要 Rust、Python 3、OpenSSL、可用的系统 TrueType 字体和本机回环网络。已缓存依赖时可设 `CARGO_NET_OFFLINE=true`。安装 dosfstools、ntfs-3g 和 blkid 可追加普通镜像测试。提供干净的 X11 测试显示和 xwininfo 可检查两种窗口。可设 `TOOLBOX_ASKLINK_PACKAGE` 和 `TOOLBOX_CLOVER_ZIP` 指向上述官方原包，增加离线验证。可设 `TOOLBOX_ZRAM_GENERATOR` 指向可信发行版的生成器可执行文件，以临时根目录检查首配和撤回。设置 `TOOLBOX_DECKY_FIXTURES` 指向含 `loader-3.3.0` 和 `loader-3.3.1` 的目录可检查系统单元的离线操作。装有 pwsh 时运行 Windows 存储模拟测试。隔离环境可设 `TOOLBOX_VIRTUAL_KWIN=1`，用独立的 D-Bus 和虚拟 KWin 检查两个 Wayland 窗口的标题、缓冲区提交及回调。检查日志和交接表中的跳过项。该脚本不挂载镜像，不运行厂商程序，不覆盖容器、虚拟机、ARM64 或 SteamOS 实机验收。

Ubuntu 22.04 CI 构建 Linux x86_64 包，执行 Rust 测试，并在核验 SHA-256 后解包启动主界面和独立 Clover 界面。另设干净 Ubuntu 运行容器以普通用户、断网验证 X11 与原生 Wayland，保存中英文 X11 截图及协议日志；只有对应 CI 成功才算通过，截图仍需目视核验。它不能代表所有 SteamOS 设备均已实测。新增模块按[兼容性规则](../COMPATIBILITY.md)和[跨设备验收清单](../TEST-PLAN.md)验证。

```sh
cargo fmt --check
cargo test --locked --no-default-features
cargo test --locked --release
cargo build --locked --release
```

## Arch Linux 运行环境验证

CI 额外在[官方 Arch Linux 容器](https://hub.docker.com/_/archlinux)中，以普通用户离线运行同一个 x86_64 发布包，检查动态库、实际 X11 窗口，以及用 OpenSSL 独立对照 Arch 生成的 TLS 包。记录所用软件包版本，不安装 Python，不刷新或改变系统证书。这是对 Arch 用户空间的补充验证，不等于 SteamOS 内核、Game Mode、设备驱动或真实机器验收。

## 兼容性构建（维护者）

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

## 字体与许可证

发布包内置经授权的 Noto Sans SC 界面字形子集，不依赖系统字体来显示内置中文按钮和说明；路径中的额外字形仍取决于系统字体。许可证见 `licenses/OFL-Toolbox-UI-SC.txt`。

项目使用木兰宽松许可证第 2 版；Slint 按随附的免版税桌面许可使用，归属信息可在应用的关于页查看。
