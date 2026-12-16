"""Stable key → typed operations, shared between the UI and parity checks."""
from dataclasses import dataclass

MANAGERS = {
    "install_flatpak_apps_gui": "FlatpakInstall",
    "uninstall_other_flatpak_apps": "FlatpakUninstall",
    "steamdeck_cache_manager": "SteamCache",
    "ge_proton_manager": "Proton",
}

@dataclass(frozen=True)
class Choice:
    label: str
    operation: str
    target: str = ""
    scope: str = "user"
    field: str = ""
    # 'inspect' requests never enter the change/confirmation flow.
    inspect: bool = False

    def args(self, value=""):
        if self.field and not value.strip():
            raise ValueError(self.field)
        if not self.field and value:
            raise ValueError("Unexpected argument")
        return self.scope, self.operation, self.target + value.strip()


def catalogue(en=False):
    def tr(zh, english):
        return english if en else zh

    def item(op, target=""):
        return [Choice(tr("操作预览", "Review"), op, target)]

    def guide(target):
        return [Choice(tr("仅打开官方说明，不自动安装或卸载", "Publisher help only; no automatic install or removal"),
                       "vendor-guide", target)]

    user = tr("当前用户", "Current user")
    system = tr("系统范围 · 可能需要系统授权", "System · may require authorization")
    uuid = tr("文件系统 UUID（16 位十六进制）", "16-digit filesystem UUID")
    recovery = Choice(tr("导出 Windows 恢复工具，不在本机执行", "Export Windows recovery tool; do not run here"),
                      "ntfs-windows-recovery", field="GPT-PARTUUID|NTFS-UUID")
    draft = Choice(tr("导出只读挂载配置草稿，不改系统", "Export read-only mount draft, no system edits"),
                   "ntfs-draft", field=uuid)
    results = {
        "install_chinese_source": [
            Choice(f"{name} · {label}", "flathub-mirror", target, scope)
            for scope, label in (("user", user), ("system", system))
            for name, target in (("USTC", "ustc"), ("USTC Unicom", "ustc-unicom"),
                                 ("USTC Mobile", "ustc-mobile"), ("CERNET", "cernet"),
                                 ("Flathub", "official"))
        ] + [Choice(tr("添加官方 Flathub", "Add official Flathub") + " · " + label,
                    "flathub", scope=scope) for scope, label in (("user", user), ("system", system))],
        "adjust_swap": [
            Choice(tr("ZRAM 均衡 · 仅导出配置", "ZRAM balanced · export only"), "zram-export", "balanced"),
            Choice(tr("ZRAM 保守 · 仅导出配置", "ZRAM conservative · export only"), "zram-export", "conservative"),
        ],
        "fix_disk_write_error": [recovery, draft],
        "fix_shared_disk": [draft, recovery],
        "clear_hosts_cache": item("hosts-steam-draft"),
        "calibrate_joystick_stick": item("deck-calibrate-sticks"),
        "calibrate_joystick_trigger": item("deck-calibrate-triggers"),
        "fix_boot": [Choice(tr("只读检查 Clover 启动顺序", "Preview Clover boot order only"),
                            "order", field=tr("EFI 挂载点，例如 /esp", "EFI mount, e.g. /esp"), inspect=True)],
        "clover_install_or_reinstall": [
            Choice(tr("校验并暂存引导文件 · 不写 EFI", "Verify and stage loader · no EFI write"),
                   "clover-release-stage", field="CLOVERX64.efi.zip"),
            Choice(tr("核对暂存内容", "Check staged loader"), "clover-release-verify", field="clover-release-…"),
            Choice(tr("生成虚拟机演练目录", "Prepare VM rehearsal directory"),
                   "clover-release-rehearse", field="clover-release-…"),
        ],
        "install_plugin_store": [
            Choice(tr("安装用户版，暂不启动", "Install user loader, keep stopped"), "decky-service-install-stopped"),
            Choice(tr("启用工具箱已安装的用户版", "Activate managed user loader"), "decky-service-activate"),
            Choice(tr("更新工具箱管理的用户版", "Update managed user loader"), "decky-service-update"),
        ],
        "uninstall_plugin_store": item("decky-service-remove"),
        "install_anydesk": item("anydesk-install"),
        "uninstall_anydesk": item("anydesk-remove"),
        "install_todesk": guide("todesk"),
        "uninstall_todesk": guide("todesk"),
        "install_asklink": [
            Choice(tr("获取并核验固定版本", "Stage verified package"), "asklink-stage"),
            Choice(tr("核验已暂存的包", "Verify staged package"), "asklink-verify"),
            Choice(tr("安装已核验的包", "Install verified package"), "asklink-install"),
        ],
        "install_yellow_duck_software": [
            Choice(tr("通过 Steam 安装", "Install through Steam"), "game-install", "lossless"),
            Choice(tr("通过 Steam 启动", "Launch through Steam"), "game-launch", "lossless"),
        ],
        "install_uu_accelerator": guide("uu"),
        "install_xunyou_accelerator": guide("xunyou"),
        "install_qiyou_accelerator": guide("qiyou"),
        "watt_toolkit_install": item("watt-install"),
        "watt_toolkit_trust_cert": [
            Choice(tr("只读检查证书，不更改系统信任", "Inspect certificate; do not alter trust"),
                   "watt-anchor", inspect=True),
        ],
        "watt_toolkit_uninstall": [
            Choice(tr("移出", "Park"), "watt-remove"), Choice(tr("还原", "Restore"), "watt-restore"),
        ],
        "update_installed_apps": [Choice(user, "update"), Choice(system, "update", scope="system")],
    }

    park, restore = tr("移出并保留", "Set aside"), tr("还原", "Restore")
    for group, targets in {
        "steam": (("Steam/config", "steam"), ("Steam/htmlcache", "steam-web")),
        "gamescope": (("gamescope", "gamescope"), ("gamescope-session", "session"),
                      (".local/share/gamescope", "gamescope-state")),
    }.items():
        results[f"emergency_{group}_reset"] = [
            Choice(f"{verb} · {name}", operation, key)
            for name, key in targets
            for verb, operation in ((park, "settings-park"), (restore, "settings-restore"))
        ]

    for key, actions in (("install", [(tr("安装", "Install"), "install")]),
                         ("uninstall", [(park, "remove"), (restore, "restore")])):
        results[f"{key}_third_party_platform"] = [
            Choice(f"{verb} · {label}", f"{name}-{op}")
            for name, label in (("epic", "Epic Games"), ("ubisoft", "Ubisoft Connect"),
                                ("battlenet", "Battle.net")) for verb, op in actions
        ]

    for key, folder, bundle in (
        ("tomoon", "ToMoon", None), ("freedeck", "Freedeck", None),
        ("decky_lsfg_vk", "Decky LSFG-VK", "lsfg"), ("decky_framegen", "Decky-Framegen", "framegen"),
        ("cheatdeck", "CheatDeck", None),
    ):
        opts = []
        for verb, op in ((tr("安装", "Install"), "install"), (tr("更新", "Update"), "update")):
            if bundle:
                opts.append(Choice(f"{verb} · {folder} ZIP", "decky-vendor-" + op,
                                   bundle + "@", field="ZIP"))
            opts.append(Choice(f"{verb} · Decky " + tr("官方商店", "official catalogue"),
                               "decky-store-" + op, field="store:" + folder))
        if key == "tomoon":
            opts += guide("tomoon")
        results[f"install_{key}_install"] = opts
        results[f"install_{key}_uninstall"] = [
            Choice(f"{park} · {folder}", "decky-plugin-remove", folder),
            Choice(f"{restore} · {folder}", "decky-plugin-restore", folder),
        ]
    for label, key in (
        (tr("已有 ZRAM · 2 GiB 上限", "Existing ZRAM · 2 GiB cap"), "zram-2g"),
        (tr("已有 ZRAM · 4 GiB 上限", "Existing ZRAM · 4 GiB cap"), "zram-4g"),
        (tr("首次设置 · 2 GiB 上限", "First setup · 2 GiB cap"), "zram-init-2g"),
        (tr("首次设置 · 4 GiB 上限", "First setup · 4 GiB cap"), "zram-init-4g"),
        (tr("撤销 ZRAM 配置", "Roll back ZRAM"), "zram-rollback"),
        (tr("恢复 ZRAM 配置", "Restore ZRAM"), "zram-restore"),
        (tr("清理旧版 Steam 域名映射", "Remove old Steam aliases"), "hosts-clean"),
        (tr("还原原始 hosts", "Restore original hosts"), "hosts-rollback"),
    ):
        group = "adjust_swap" if key.startswith("zram-") else "clear_hosts_cache"
        results[group].append(Choice(label + " · " + system, "classic-setting", key, "system"))
    return results
