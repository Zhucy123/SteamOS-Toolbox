//! Outbound KDE KRDC client only. No RDP/VNC hosts, secrets or server setup.
use crate::flatpak::{self, Scope};
use std::{
    env,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const APP_ID: &str = "org.kde.krdc";
const APP_REF: &str = "app/org.kde.krdc/x86_64/stable";

#[derive(Clone, Copy, Debug)]
pub enum Request {
    Install,
    Launch,
    Remove,
}

impl Request {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "krdc-install" => Ok(Self::Install),
            "krdc-launch" => Ok(Self::Launch),
            "krdc-remove" => Ok(Self::Remove),
            _ => Err("Unknown KRDC action."),
        }
    }

    pub fn describe(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Install, true) => {
                "Install the exact stable x86-64 KDE KRDC Flatpak from official Flathub for this user; it may also install the KDE runtime. No remote desktop server is enabled."
            }
            (Self::Install, false) => {
                "从官方 Flathub 为当前用户安装 KDE KRDC 的 x86-64 稳定版，可能同时安装 KDE 运行库。不启用远程服务。"
            }
            (Self::Launch, true) => {
                "Open the user-installed KDE KRDC client without passing a host, credentials, or connection file. You choose the device in KRDC."
            }
            (Self::Launch, false) => {
                "打开当前用户安装的 KDE KRDC 客户端，不传入主机、凭据或连接文件。请在 KRDC 中自行选择设备。"
            }
            (Self::Remove, true) => {
                "Remove only the stable x86-64 KRDC app from this user. Keep settings, bookmarks and runtimes."
            }
            (Self::Remove, false) => {
                "仅卸载当前用户安装的 KRDC x86-64 稳定版，保留设置、书签和运行库。"
            }
        }
    }

    pub fn execute(self) -> Result<String, String> {
        if unsafe { libc::geteuid() } == 0 || !cfg!(target_arch = "x86_64") {
            return Err("Use KRDC as a regular user on x86-64 Linux.".into());
        }
        match self {
            Self::Install => {
                flatpak::require_official_flathub(Scope::User)?;
                check_candidate()?;
                flatpak::run(
                    Scope::User,
                    &["install", "--noninteractive", "flathub", APP_REF],
                )?;
                require_installed()?;
                Ok("Installed stable user KRDC. No desktop sharing service was enabled.".into())
            }
            Self::Launch => {
                if !["DISPLAY", "WAYLAND_DISPLAY"]
                    .iter()
                    .any(|name| env::var_os(name).is_some_and(|v| !v.is_empty()))
                {
                    return Err("Open a graphical Desktop Mode session to start KRDC.".into());
                }
                flatpak::require_official_flathub(Scope::User)?;
                require_installed()?;
                launch()
            }
            Self::Remove => {
                require_installed()?;
                flatpak::run(Scope::User, &["uninstall", "--noninteractive", APP_REF])?;
                Ok("Removed stable user KRDC. Settings and runtimes were kept.".into())
            }
        }
    }
}

fn check_candidate() -> Result<(), String> {
    let mut cmd = Command::new("flatpak");
    cmd.args(["--user", "remote-info", "--show-ref", "flathub", APP_REF]);
    let answer = flatpak::read_columns(cmd, Duration::from_secs(25))
        .map_err(|e| format!("Could not read the official KRDC Flatpak ref: {e}"))?;
    if answer.trim() != APP_REF {
        return Err("Official Flathub did not return the exact stable KRDC ref.".into());
    }
    Ok(())
}

fn require_installed() -> Result<(), String> {
    let mut cmd = Command::new("flatpak");
    cmd.args([
        "--user",
        "info",
        "--arch=x86_64",
        "--show-origin",
        APP_ID,
        "stable",
    ]);
    let origin = flatpak::read_columns(cmd, Duration::from_secs(8))
        .map_err(|_| "No stable x86-64 KRDC is installed for this user.")?;
    if origin.trim() != "flathub" {
        return Err("The selected KRDC installation did not come from Flathub.".into());
    }
    Ok(())
}

fn launch() -> Result<String, String> {
    let mut child = Command::new("flatpak")
        .args(["--user", "run", APP_REF])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start KRDC: {e}"))?;
    let deadline = Instant::now() + Duration::from_millis(400);
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(exit) if exit.success() => break,
            Some(exit) => return Err(format!("KRDC could not start: {exit}")),
            None if Instant::now() >= deadline => {
                thread::spawn(move || {
                    let _ = child.wait();
                });
                break;
            }
            None => thread::sleep(Duration::from_millis(25)),
        }
    }
    Ok("KRDC launch requested. The Toolbox did not select a host or verify a connection.".into())
}
