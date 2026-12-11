//! Fixed publisher support pages only; no vendor downloads, execution or setup.
#[derive(Debug, Clone, Copy)]
pub enum Guide {
    AnyDesk,
    ToDesk,
    AskLink,
    NetEase,
    Xunyou,
    Qiyou,
    ToMoon,
}

struct Details {
    name: &'static str,
    page: &'static str,
    en: &'static str,
    zh: &'static str,
}

impl Guide {
    pub fn parse(id: &str) -> Result<Self, &'static str> {
        match id {
            "anydesk" => Ok(Self::AnyDesk),
            "todesk" => Ok(Self::ToDesk),
            "asklink" => Ok(Self::AskLink),
            "uu" => Ok(Self::NetEase),
            "xunyou" => Ok(Self::Xunyou),
            "qiyou" => Ok(Self::Qiyou),
            "tomoon" => Ok(Self::ToMoon),
            _ => Err(
                "Use a listed publisher ID: anydesk, todesk, asklink, uu, xunyou, qiyou, or tomoon.",
            ),
        }
    }

    fn details(self) -> Details {
        match self {
            Self::AnyDesk => Details {
                name: "AnyDesk",
                page: "https://support.anydesk.com/supported-operating-systems",
                en: "SteamOS is not on the vendor's supported list. The vendor documents outgoing-only sessions on Wayland; incoming sessions require Xorg.",
                zh: "厂商支持清单未列出 SteamOS。厂商说明 Wayland 只能主动连接；被控需要 Xorg。",
            },
            Self::ToDesk => Details {
                name: "ToDesk",
                page: "https://docs.todesk.com/linux.html",
                en: "The publisher lists Linux packages and system service instructions. An Arch Linux listing does not establish SteamOS support.",
                zh: "厂商提供 Linux 包和系统服务说明；列出 Arch Linux 不代表支持 SteamOS。",
            },
            Self::AskLink => Details {
                name: "AskLink",
                page: "https://www.asklink.com/download/personal",
                en: "The publisher lists a Linux client. SteamOS installation, incoming sessions, and removal have not been verified.",
                zh: "厂商列出 Linux 客户端；尚未验证 SteamOS 上的安装、被控或卸载。",
            },
            Self::NetEase => Details {
                name: "网易 UU / NetEase UU",
                page: "https://uu.163.com/console/",
                en: "This is NetEase's console acceleration page. No on-device installer or non-Deck hardware support has been verified.",
                zh: "这是网易主机加速官网；未验证掌机本地安装包或非 Steam Deck 设备。",
            },
            Self::Xunyou => Details {
                name: "迅游 / Xunyou",
                page: "https://www.xunyou.com/download.shtml",
                en: "The vendor's download page is not evidence that the old Steam Deck plugin is still supported. No SteamOS installer is verified.",
                zh: "厂商下载页无法证明旧 Steam Deck 插件仍受支持；未验证 SteamOS 安装包。",
            },
            Self::Qiyou => Details {
                name: "奇游联机宝 / Qiyou",
                page: "https://www.qiyou.cn/main/ljb-overview",
                en: "The publisher documents a Steam Deck plugin and external router/box options. The Toolbox has not verified a SteamOS installer or non-Deck support.",
                zh: "厂商列出 Steam Deck 插件和路由器、加速盒方案。工具箱未验证 SteamOS 安装包或非 Steam Deck 设备。",
            },
            Self::ToMoon => Details {
                name: "ToMoon",
                page: "https://github.com/YukiCoco/ToMoon",
                en: "This is the upstream SteamOS Decky network tool. Runtime privileges, network changes, and safe rollback have not been verified by the Toolbox.",
                zh: "这是 SteamOS 的 Decky 网络工具上游。工具箱未验证运行权限、网络改动或可靠回退。",
            },
        }
    }

    pub fn describe(self, en: bool) -> String {
        let d = self.details();
        if en {
            format!(
                "{}: {}\n\nOn confirmation, hand only this official page to the desktop browser: {}\nNo installation, download, remote session, or system change is done by the Toolbox.",
                d.name, d.en, d.page
            )
        } else {
            format!(
                "{}：{}\n\n确认后只交给桌面浏览器打开这个官方网页：{}\n工具箱不下载安装、不发起远程会话、不修改系统。",
                d.name, d.zh, d.page
            )
        }
    }

    pub fn open(self) -> Result<Option<String>, String> {
        if unsafe { libc::geteuid() } == 0 {
            return Err("Open official pages as the ordinary desktop user.".into());
        }
        let page = self.details().page;
        crate::gaming::dispatch("xdg-open", &[page])?;
        Ok(Some(page.into()))
    }
}
