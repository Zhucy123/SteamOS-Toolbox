/// Curated from the legacy catalog. Availability is resolved by Flathub at install time.
pub const APPS: &[(&str, &str, &str)] = &[
    ("微信", "WeChat", "com.tencent.WeChat"),
    ("QQ", "QQ", "com.tencent.QQ"),
    ("WPS Office", "WPS Office", "com.wps.Office"),
    ("钉钉", "DingTalk", "com.dingtalk.DingTalk"),
    ("飞书", "Feishu", "cn.feishu.Feishu"),
    ("腾讯会议", "Wemeet", "com.tencent.wemeet"),
    ("Telegram", "Telegram", "org.telegram.desktop"),
    ("Discord", "Discord", "com.discordapp.Discord"),
    ("Edge浏览器", "Microsoft Edge", "com.microsoft.Edge"),
    ("Google浏览器", "Google Chrome", "com.google.Chrome"),
    ("Chromium 浏览器", "Chromium", "org.chromium.Chromium"),
    ("Firefox", "Firefox", "org.mozilla.firefox"),
    ("QQ音乐", "QQ Music", "com.qq.QQmusic"),
    (
        "网易云音乐",
        "NetEase Cloud Music",
        "com.github.gmg137.netease-cloud-music-gtk",
    ),
    ("VLC", "VLC", "org.videolan.VLC"),
    ("Spotify", "Spotify", "com.spotify.Client"),
    ("百度网盘", "Baidu Netdisk", "com.baidu.NetDisk"),
    ("迅雷", "Thunder", "com.xunlei.Thunder"),
    ("LibreOffice", "LibreOffice", "org.libreoffice.LibreOffice"),
    ("Obsidian", "Obsidian", "md.obsidian.Obsidian"),
    ("Joplin", "Joplin", "net.cozic.joplin_desktop"),
    ("Thunderbird", "Thunderbird", "org.mozilla.thunderbird"),
    ("OBS Studio", "OBS Studio", "com.obsproject.Studio"),
    ("GIMP", "GIMP", "org.gimp.GIMP"),
    ("Krita", "Krita", "org.kde.krita"),
    ("Inkscape", "Inkscape", "org.inkscape.Inkscape"),
    ("Audacity", "Audacity", "org.audacityteam.Audacity"),
    ("Blender", "Blender", "org.blender.Blender"),
    (
        "KRDC 远程桌面客户端",
        "KRDC Remote Desktop Client",
        crate::remote_desktop::KRDC_ID,
    ),
    ("RustDesk", "RustDesk", "com.rustdesk.RustDesk"),
    ("Remmina", "Remmina", "org.remmina.Remmina"),
    (
        "Bottles（Windows 兼容环境）",
        "Bottles (Windows compatibility)",
        "com.usebottles.bottles",
    ),
    ("Lutris", "Lutris", "net.lutris.Lutris"),
    ("Heroic", "Heroic", "com.heroicgameslauncher.hgl"),
    (
        "Prism Launcher",
        "Prism Launcher",
        "org.prismlauncher.PrismLauncher",
    ),
    ("RetroArch", "RetroArch", "org.libretro.RetroArch"),
    ("PCSX2", "PCSX2", "net.pcsx2.PCSX2"),
    ("Dolphin", "Dolphin Emulator", "org.DolphinEmu.dolphin-emu"),
    ("Flatseal", "Flatseal", "com.github.tchx84.Flatseal"),
    (
        "Fcitx 5 中文输入法",
        "Fcitx 5 Chinese Input",
        "org.fcitx.Fcitx5",
    ),
];

pub const FCITX_ADDON: &str = "org.fcitx.Fcitx5.Addon.ChineseAddons";

/// Aliases retained only for the same product. Chromium is a separate listing.
pub fn candidates(id: &str) -> &[&str] {
    match id {
        "com.wps.Office" => &["com.wps.Office", "cn.wps.wps-office", "com.kingsoft.wps"],
        "com.tencent.WeChat" => &["com.tencent.WeChat", "com.qq.weixin"],
        "com.tencent.QQ" => &["com.tencent.QQ", "com.qq.QQ", "com.tencent.qq"],
        "com.qq.QQmusic" => &["com.qq.QQmusic", "com.tencent.QQmusic"],
        "com.baidu.NetDisk" => &["com.baidu.NetDisk", "com.baidu.pan"],
        _ => &[],
    }
}

pub fn canon(id: &str) -> &str {
    APPS.iter()
        .find_map(|&(_, _, primary)| candidates(primary).contains(&id).then_some(primary))
        .unwrap_or(id)
}

pub fn matches_id(primary: &str, installed: &str) -> bool {
    primary == installed || candidates(primary).contains(&installed)
}

pub fn has_addon(id: &str) -> bool {
    id == "org.fcitx.Fcitx5"
}

/// The desktop picker groups several legacy search labels into one category.
/// Keep the original terms searchable even when they have no separate tab.
fn group(primary: &str) -> (i32, &'static str) {
    match primary {
        "com.tencent.WeChat"
        | "com.tencent.QQ"
        | "com.dingtalk.DingTalk"
        | "cn.feishu.Feishu"
        | "com.tencent.wemeet"
        | "org.telegram.desktop"
        | "com.discordapp.Discord" => (1, "通讯 聊天 chat"),
        "org.mozilla.thunderbird" => (1, "通讯 办公 邮件 office email"),
        "com.microsoft.Edge"
        | "com.google.Chrome"
        | "org.chromium.Chromium"
        | "org.mozilla.firefox" => (2, "浏览器 browser web"),
        "com.qq.QQmusic"
        | "com.github.gmg137.netease-cloud-music-gtk"
        | "org.videolan.VLC"
        | "com.spotify.Client" => (3, "影音 媒体 media"),
        "com.obsproject.Studio"
        | "org.gimp.GIMP"
        | "org.kde.krita"
        | "org.inkscape.Inkscape"
        | "org.audacityteam.Audacity"
        | "org.blender.Blender" => (3, "创作工具 媒体 creative media"),
        "com.wps.Office" | "org.libreoffice.LibreOffice" => (4, "办公 office"),
        "md.obsidian.Obsidian" | "net.cozic.joplin_desktop" => (4, "办公 笔记写作 office notes"),
        "com.usebottles.bottles"
        | "net.lutris.Lutris"
        | "com.heroicgameslauncher.hgl"
        | "org.prismlauncher.PrismLauncher"
        | "org.libretro.RetroArch"
        | "net.pcsx2.PCSX2"
        | "org.DolphinEmu.dolphin-emu"
        | "com.valvesoftware.Steam"
        | "io.github.streetpea.Chiaki4deck"
        | "org.yuzu_emu.yuzu" => (5, "游戏工具 games"),
        "com.baidu.NetDisk" | "com.xunlei.Thunder" => (6, "网盘下载 工具 downloads tools"),
        "com.github.tchx84.Flatseal" | "org.fcitx.Fcitx5" => (6, "系统工具 system tools"),
        "com.rustdesk.RustDesk" | "org.remmina.Remmina" | "org.kde.krdc" => {
            (6, "远程控制 远程桌面 工具 remote desktop tools")
        }
        _ => (7, ""),
    }
}

pub fn category(id: &str) -> i32 {
    group(canon(id)).0
}

/// The caller normalizes the search text once for the whole list.
pub fn matches_query(id: &str, query: &str) -> bool {
    APPS.iter().any(|&(zh, en, primary)| {
        matches_id(primary, id)
            && (zh.to_lowercase().contains(query)
                || en.to_lowercase().contains(query)
                || group(primary).1.contains(query)
                || candidates(primary)
                    .iter()
                    .any(|alias| alias.to_lowercase().contains(query)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_groups_and_aliases_remain_searchable() {
        for (id, query) in [
            ("com.qq.QQ", "通讯"),
            ("com.qq.weixin", "微信"),
            ("com.qq.QQ", "com.tencent.qq"),
            ("org.fcitx.Fcitx5", "中文输入法"),
            ("md.obsidian.Obsidian", "笔记写作"),
            ("org.kde.krita", "创作工具"),
            ("com.baidu.pan", "网盘下载"),
            ("org.remmina.Remmina", "远程控制"),
            ("com.tencent.QQmusic", "qq music"),
        ] {
            assert!(matches_query(id, query), "{id} {query}");
        }
        assert!(!matches_query("org.chromium.Chromium", "google"));
        assert!(!matches_query("com.qq.QQmusic", "通讯"));
    }
}
