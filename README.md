# SteamOS Toolbox

面向 SteamOS 桌面模式的 Rust + Slint 工具箱。当前是 **第一阶段只读预览 (0.1.0)**，不是旧版 40 余项功能的完整替代。旧版仓库继续独立使用。

## 当前可用

- 系统概览：系统、设备、内核、内存和根挂载的读写状态。
- Flatpak 清单：分开显示用户和系统安装；缺少 Flatpak 不影响其他页面。
- Steam 缓存预览：从常见 Steam 路径和 `libraryfolders.vdf` 发现多个库（包括已挂载的 SD 卡库）。统计着色器缓存与 Proton 兼容数据的逻辑文件大小，不跟随缓存内符号链接，不删除内容。
- 中英文界面。应用不访问网络、不执行安装或系统写入，不使用 sudo。

## 启动与开发

在 SteamOS 桌面模式解压 Linux x86_64 测试包，执行 `./steamdeck-toolbox`。构建机需要 Rust，运行二进制不需要 Rust、Python、GTK 或 VTE；仍需要兼容的 Linux 图形和基础运行库。中文显示依赖系统可用字体；此版本的目标是实机验证，而非保证覆盖所有 SteamOS 版本。

```sh
cargo run --locked
cargo test --locked
cargo test --locked --no-default-features
cargo fmt --check
```

没图形会话也能检查核心功能：

```sh
steamdeck-toolbox --inspect system
steamdeck-toolbox --inspect flatpak --en
steamdeck-toolbox --inspect caches
```

`src/{system,flatpak,cache}.rs` 是独立的只读能力，`src/main.rs` 把报告交给界面和命令行，`ui/main.slint` 只负责界面。上游依赖由 `Cargo.lock` 固定。

项目保留木兰宽松许可证第 2 版；Slint 按随附的免版税桌面许可使用，应用 About 页面有归属标识。
