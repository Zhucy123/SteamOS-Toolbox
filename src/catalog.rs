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
    ("QQ音乐", "QQ音乐", "com.qq.QQmusic"),
    (
        "网易云音乐",
        "NetEase Cloud Music",
        "com.github.gmg137.netease-cloud-music-gtk",
    ),
    ("VLC", "VLC", "org.videolan.VLC"),
    ("Spotify", "Spotify", "com.spotify.Client"),
    ("百度网盘", "百度网盘", "com.baidu.NetDisk"),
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
    ("Fcitx 5", "Fcitx 5", "org.fcitx.Fcitx5"),
];

pub const FCITX_ADDON: &str = "org.fcitx.Fcitx5.Addon.ChineseAddons";

/// Aliases retained only for the same product. Chromium is a separate listing.
pub fn candidates(id: &str) -> &[&str] {
    match id {
        "com.wps.Office" => &["com.wps.Office", "cn.wps.wps-office", "com.kingsoft.wps"],
        "com.tencent.WeChat" => &["com.tencent.WeChat", "com.qq.weixin"],
        "com.qq.QQ" => &["com.qq.QQ", "com.tencent.qq"],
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
