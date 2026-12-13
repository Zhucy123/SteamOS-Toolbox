# 命令行参考

以下命令从程序所在目录运行。先阅读预览，核对作用范围和目标。带有示例标识、路径或版本的命令需要替换为本机实际值。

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
./steamos-toolbox --action flatpak-launch org.mozilla.firefox --user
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
