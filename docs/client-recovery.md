# Steam 与 Gamescope 恢复

适用于 x86_64 桌面模式。请先保存游戏内进度，正常退出游戏、Steam 和 Gamescope，使用普通桌面帐号运行。不要在游戏模式下操作。工具箱不会强制结束进程，也不会自动启动或重启客户端。

进入 **系统优化 → 急救重置**，先选择要处理的内容，再点「备份并重置」。核对确认框中的路径和影响后再执行。完成后请手动启动客户端验证。如果效果不理想，退出客户端，选择**相同版本、相同项目**，点「恢复备份」并确认。

| 现象 | 优先尝试 | 重置时实际移出的内容 |
| --- | --- | --- |
| Steam 网页空白、登录界面转圈 | Steam 网页缓存 | 客户端目录的 `.cef-cache/`、`config/htmlcache/`、`appcache/httpcache/` 和用户的 Steam `htmlcache/` |
| 客户端本地设置损坏 | Steam 客户端设置 | 客户端目录的 `config/config.vdf`、`registry.vdf`，以及用户目录的 `.steam/registry.vdf`。可能需要重新登录或设置客户端 |
| 游戏模式显示配置异常 | Gamescope 会话与设置 | 仅 `~/.config/gamescope/`、`~/.config/gamescope-session/` 和 `~/.local/share/gamescope/`。不改 KWin 或 KDE 桌面显示配置 |

原生 Steam 的客户端目录是 `~/.local/share/Steam/`，用户网页缓存为 `~/.cache/Steam/htmlcache/`。Flatpak 版以 `~/.var/app/com.valvesoftware.Steam/` 为基准，分别使用 `data/Steam/`、`cache/Steam/htmlcache/` 和 `.steam/registry.vdf`。只移动已有项目，不接受自定义路径。工具箱不移动整个 Steam 配置文件夹、`loginusers.vdf`、`steamui`、`steamapps`、`userdata`、Proton 前缀或 Steam PID 文件，不清理临时套接字。不能保证这些操作能解决所有黑屏或客户端启动故障。

## 备份与中断恢复

- 原件在同一文件系统内移到私有目录 `~/.steamos-toolbox-recovery/<组名>/`，不是复制到另一块磁盘。组名为 `steam-cache`、`steam-config`、`flatpak-cache`、`flatpak-config` 或 `gamescope`。不要把备份公开，设置或缓存可能包含登录信息。
- 每组保留一个待恢复备份。不覆盖已有备份。恢复时如果客户端已生成新内容，工具箱会将它与原件交换；新内容和记录保留在结果中显示的 `<组名>-closed-<时间戳>/` 内，**不会自动删除**。这里的备份不属于游戏缓存管理页，请从「设备与恢复」操作。
- 发现活动客户端、目标或父目录为链接、权限不安全、挂载点冲突、文件系统不支持原子重命名或备份记录异常时，操作可能被拒绝。工具箱不会尝试强行修复这些条件。请在操作结束前保持客户端关闭。
- 若中途失败，工具箱会在安全时尝试撤回已完成的移动。若检测到客户端启动或无法核实状态，会保留恢复记录。再次正常退出客户端后，对同一组执行「恢复备份」。如果仍提示备份已改变或缺失，请保留整个备份目录并核对原件，不要用新文件覆盖。

## 命令行

不带 `--apply` 只查看范围；加上它才执行。只支持当前用户，不接受路径参数或 `--system`。

```sh
./steamos-toolbox --action steam-cache-reset
./steamos-toolbox --action steam-cache-reset --apply
# 需要撤销时，先再次退出客户端
./steamos-toolbox --action steam-cache-restore --apply
```

客户端设置改用 `steam-config-reset` / `steam-config-restore`；Gamescope 使用 `gamescope-reset` / `gamescope-restore`。Flatpak Steam 的四个操作需要在操作名末尾加 `-flatpak`，例如 `steam-config-restore-flatpak`。
