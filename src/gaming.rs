//! User-space game launcher handoffs and read-only Decky inventory.
use crate::flatpak::{self, Scope};
use serde::Deserialize;
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Epic,
    Ubisoft,
    BattleNet,
    Decky,
    Lossless,
}

impl Entry {
    pub const ALL: [Self; 4] = [Self::Epic, Self::Ubisoft, Self::BattleNet, Self::Decky];

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "epic" => Self::Epic,
            "ubisoft" => Self::Ubisoft,
            "battlenet" => Self::BattleNet,
            "decky" => Self::Decky,
            "lossless" => Self::Lossless,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Epic => "Epic Games",
            Self::Ubisoft => "Ubisoft Connect",
            Self::BattleNet => "Battle.net",
            Self::Decky => "Decky Loader",
            Self::Lossless => "Lossless Scaling",
        }
    }

    pub fn client(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Epic => Some(("Heroic", "com.heroicgameslauncher.hgl")),
            Self::Ubisoft | Self::BattleNet => Some(("Lutris", "net.lutris.Lutris")),
            Self::Decky | Self::Lossless => None,
        }
    }

    pub fn guide(self) -> &'static str {
        match self {
            Self::Epic => "https://heroicgameslauncher.com/",
            Self::Ubisoft => "https://lutris.net/games/ubisoft-connect/",
            Self::BattleNet => "https://lutris.net/games/battlenet/",
            Self::Decky => "https://github.com/SteamDeckHomebrew/decky-loader",
            Self::Lossless => "https://store.steampowered.com/app/993090/Lossless_Scaling/",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Install,
    Launch,
    Guide,
}

#[derive(Clone, Copy, Debug)]
pub struct Request {
    entry: Entry,
    task: Task,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        let entry =
            Entry::parse(target).ok_or("Choose epic, ubisoft, battlenet, decky or lossless.")?;
        let task = match op {
            "game-install" => Task::Install,
            "game-launch" => Task::Launch,
            "game-guide" => Task::Guide,
            _ => return Err("Unknown gaming action."),
        };
        if entry == Entry::Decky && task != Task::Guide {
            return Err("Decky has no user-space installer here. Use the official guide.");
        }
        Ok(Self { entry, task })
    }

    pub fn describe(self, english: bool) -> String {
        if self.entry == Entry::Lossless {
            return match (self.task, english) {
                (Task::Install, true) => "Open the Steam install prompt for Lossless Scaling (993090). Steam handles your license and download; no purchase or login is performed by Toolbox.".into(),
                (Task::Install, false) => "打开 Steam 中 Lossless Scaling（993090）的安装入口。许可及下载由 Steam 完成，工具箱不会购买或登录。".into(),
                (Task::Launch, true) => "Ask Steam to launch Lossless Scaling (993090). No files or game launch options are changed.".into(),
                (Task::Launch, false) => "请求 Steam 启动 Lossless Scaling（993090）。不修改文件或游戏启动选项。".into(),
                (Task::Guide, true) => format!("Open the official Steam page for Lossless Scaling: {}", self.entry.guide()),
                (Task::Guide, false) => format!("打开 Lossless Scaling 的 Steam 官方页面：{}", self.entry.guide()),
            };
        }

        let platform = self.entry.name();
        let client = self.entry.client().map_or("", |(name, _)| name);
        match (self.task, english) {
            (Task::Install, true) => format!(
                "Install {client} for the current user to set up {platform}. Adds the official Flathub remote if missing. Does not install the vendor launcher or sign in."
            ),
            (Task::Install, false) => format!(
                "为当前用户安装 {client}，用于配置 {platform}。缺少 Flathub 时添加官方源；不会安装厂商启动器或登录账号。"
            ),
            (Task::Launch, true) => format!(
                "Open {client} to configure {platform}. No vendor installer or credentials are supplied."
            ),
            (Task::Launch, false) => {
                format!("打开 {client}，由你在其中配置 {platform}。不会运行厂商安装器或填写账号。")
            }
            (Task::Guide, true) => format!(
                "Open the upstream guide for {platform} in your browser: {}",
                self.entry.guide()
            ),
            (Task::Guide, false) => {
                format!("在浏览器打开 {platform} 的上游指南：{}", self.entry.guide())
            }
        }
    }

    pub fn execute(self) -> Result<Option<String>, String> {
        if self.entry == Entry::Lossless {
            let url = match self.task {
                Task::Install => "steam://install/993090",
                Task::Launch => "steam://rungameid/993090",
                Task::Guide => self.entry.guide(),
            };
            dispatch("xdg-open", &[url])?;
            return Ok(Some(format!(
                "Passed to the desktop handler: {url}. Steam account and entitlement are not checked."
            )));
        }

        match self.task {
            Task::Guide => {
                dispatch("xdg-open", &[self.entry.guide()])?;
                Ok(Some(self.entry.guide().to_string()))
            }
            Task::Install | Task::Launch => {
                let (client, id) = self.entry.client().ok_or("No Flatpak client available.")?;
                if self.task == Task::Install {
                    flatpak::add_flathub(Scope::User)?;
                    flatpak::install(Scope::User, &[id.to_owned()]).map_err(|e| format!("Flathub setup succeeded and may have added the user remote. Installation of {id} failed: {e}"))?;
                } else {
                    dispatch("flatpak", &["run", id])?;
                }
                Ok(Some(client.into()))
            }
        }
    }
}

pub(crate) fn dispatch(program: &str, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(args);
    dispatch_command(command, program)
}

pub(crate) fn dispatch_command(mut command: Command, program: &str) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let deadline = Instant::now() + Duration::from_millis(600);
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "{program} exited with {status}. Check the app installation or desktop handler."
                ))
            };
        }
        if Instant::now() >= deadline {
            // Long-lived client: the request was started, not verified as signed in.
            thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
        thread::sleep(Duration::from_millis(30));
    }
}

#[derive(Debug, Default)]
pub struct Decky {
    pub loader_present: bool,
    pub plugins: Vec<(String, Option<String>)>,
    pub skipped: usize,
    pub available: bool,
}

#[derive(Deserialize)]
struct Manifest {
    name: Option<String>,
    version: Option<String>,
}

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(100)
        .collect()
}

fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn manifest(path: &Path) -> io::Result<Manifest> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return Err(io::Error::other("Invalid Decky manifest file."));
    }
    let mut data = Vec::new();
    file.take(64 * 1024 + 1).read_to_end(&mut data)?;
    if data.len() > 64 * 1024 {
        return Err(io::Error::other("Manifest is too large."));
    }
    serde_json::from_slice(&data).map_err(io::Error::other)
}

pub fn decky() -> Decky {
    match env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        Some(home) => inspect_decky(&home),
        None => Decky::default(),
    }
}

fn inspect_decky(home: &Path) -> Decky {
    let base = home.join("homebrew");
    if !real_dir(&base) {
        return Decky::default();
    }
    let mut status = Decky {
        available: true,
        loader_present: real_dir(&base.join("services"))
            && fs::symlink_metadata(base.join("services/PluginLoader")).is_ok_and(|m| m.is_file()),
        ..Decky::default()
    };
    let dir = base.join("plugins");
    if !real_dir(&dir) {
        return status;
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        status.skipped += 1;
        return status;
    };
    for (i, entry) in entries.enumerate() {
        if i >= 256 {
            status.skipped += 1;
            break;
        }
        let Ok(entry) = entry else {
            status.skipped += 1;
            continue;
        };
        if !entry.file_type().is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let data = match manifest(&entry.path().join("plugin.json")) {
            Ok(meta) => meta,
            Err(_) => {
                status.skipped += 1;
                continue;
            }
        };
        let version = data
            .version
            .or_else(|| manifest(&entry.path().join("package.json")).ok()?.version);
        let name = data
            .name
            .as_deref()
            .map(clean)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| clean(&entry.file_name().to_string_lossy()));
        status.plugins.push((
            name,
            version
                .as_deref()
                .map(clean)
                .filter(|n| !n.trim().is_empty()),
        ));
    }
    status.plugins.sort_unstable();
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_fixed_platform_requests() {
        assert!(Request::parse("game-install", "decky").is_err());
        assert!(Request::parse("game-guide", "https://bad.example").is_err());
        assert!(
            Request::parse("game-launch", "ubisoft")
                .unwrap()
                .describe(true)
                .contains("Lutris")
        );
        assert_eq!(
            Entry::Epic.client(),
            Some(("Heroic", "com.heroicgameslauncher.hgl"))
        );
    }

    #[test]
    fn reads_manifest_and_package_version_but_ignores_manifest_symlinks() {
        let home = tempfile::tempdir().unwrap();
        let base = home.path().join("homebrew");
        fs::create_dir_all(base.join("services")).unwrap();
        fs::write(base.join("services/PluginLoader"), "").unwrap();
        let p = base.join("plugins/RealPlugin");
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("plugin.json"), r#"{"name":"Test\nPlugin"}"#).unwrap();
        fs::write(p.join("package.json"), r#"{"version":"2.3.4"}"#).unwrap();
        let odd = base.join("plugins/FakePlugin");
        fs::create_dir_all(&odd).unwrap();
        std::os::unix::fs::symlink(p.join("plugin.json"), odd.join("plugin.json")).unwrap();
        let report = inspect_decky(home.path());
        assert!(report.loader_present);
        assert_eq!(
            report.plugins,
            [("TestPlugin".into(), Some("2.3.4".into()))]
        );
        assert_eq!(report.skipped, 1);
    }
}
