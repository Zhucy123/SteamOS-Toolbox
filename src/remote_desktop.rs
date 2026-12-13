//! Explicit, user-scoped Flatpak operations. Never pass a host or connection file.
use crate::flatpak::{self, Scope};
pub const KRDC_ID: &str = "org.kde.krdc";
use std::{
    env,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
enum Client {
    Krdc,
    AnyDesk,
}

#[derive(Clone, Copy, Debug)]
enum Operation {
    Install,
    Update,
    Launch,
    Remove,
}

#[derive(Clone, Copy, Debug)]
pub struct Request(Client, Operation);

impl Request {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        let (name, op) = value.split_once('-').ok_or("Missing client operation.")?;
        let client = match name {
            "krdc" => Client::Krdc,
            "anydesk" => Client::AnyDesk,
            _ => return Err("Unknown client."),
        };
        let op = match op {
            "install" => Operation::Install,
            "update" => Operation::Update,
            "launch" => Operation::Launch,
            "remove" => Operation::Remove,
            _ => return Err("Unknown client operation."),
        };
        Ok(Self(client, op))
    }

    pub fn can_cancel(self) -> bool {
        matches!(self.1, Operation::Install | Operation::Update)
    }

    fn client(self) -> (&'static str, &'static str) {
        match self.0 {
            Client::Krdc => ("KDE KRDC", KRDC_ID),
            Client::AnyDesk => ("AnyDesk", "com.anydesk.Anydesk"),
        }
    }

    pub fn describe(self, en: bool) -> String {
        let (name, id) = self.client();
        let action = match (self.1, en) {
            (Operation::Install, true) => {
                "Install the stable x86-64 app from Flathub for this user, including required runtimes. No launch."
            }
            (Operation::Install, false) => {
                "从 Flathub 安装当前用户的 x86-64 稳定版及所需运行库。安装后不启动。"
            }
            (Operation::Update, true) => {
                "Update this user's stable x86-64 Flatpak from Flathub. Close the app first."
            }
            (Operation::Update, false) => {
                "请先退出程序。只更新当前用户的这个 Flathub x86-64 稳定版。"
            }
            (Operation::Launch, true) => {
                "Open this user's client without a host or connection file. Check sharing permissions in the app."
            }
            (Operation::Launch, false) => {
                "打开当前用户的客户端，不传入主机或连接文件。请在应用中核对共享权限。"
            }
            (Operation::Remove, true) => {
                "Remove only this user's stable x86-64 Flatpak. Keep settings and runtimes."
            }
            (Operation::Remove, false) => {
                "仅卸载当前用户的 x86-64 稳定版 Flatpak，保留设置和运行库。"
            }
        };
        let note = match (self.0, en) {
            (Client::AnyDesk, true) => {
                "This is the Flathub build. The legacy portable copy is separate. No automatic remote connection is requested."
            }
            (Client::AnyDesk, false) => {
                "这是 Flathub 版本，与旧便携版独立。工具箱不请求自动远程连接。"
            }
            (Client::Krdc, true) => "No remote desktop server is enabled.",
            (Client::Krdc, false) => "不启用远程服务。",
        };
        format!("{name} ({id})\n{action}\n{note}")
    }

    pub fn execute(self, cancel: &AtomicBool) -> Result<String, String> {
        if unsafe { libc::geteuid() } == 0 || !cfg!(target_arch = "x86_64") {
            return Err("Use the desktop client as a regular user on x86-64 Linux.".into());
        }
        let (name, id) = self.client();
        let reference = format!("app/{id}/x86_64/stable");
        if !matches!(self.1, Operation::Remove) {
            flatpak::check_official_flathub(Scope::User, cancel)?;
        }
        if !matches!(self.1, Operation::Install) {
            require_installed(id, cancel)?;
        }
        match self.1 {
            Operation::Install | Operation::Update => {
                let mut cmd = Command::new("flatpak");
                cmd.args(["--user", "remote-info", "--show-ref", "flathub", &reference]);
                let answer = flatpak::read_cancellable(cmd, Duration::from_secs(25), cancel)
                    .map_err(|e| format!("Could not read the Flathub ref for {name}: {e}"))?;
                if answer.trim() != reference {
                    return Err(format!(
                        "Flathub did not return the exact stable {name} ref."
                    ));
                }
                let action: &[&str] = if matches!(self.1, Operation::Install) {
                    &["install", "--noninteractive", "flathub", &reference]
                } else {
                    &["update", "--noninteractive", &reference]
                };
                flatpak::run_cancellable(Scope::User, action, cancel)?;
                // Once Flatpak succeeds, report the actual state even if cancellation raced with exit.
                require_installed(id, &AtomicBool::new(false)).map_err(|e| {
                    format!("Flatpak completed, but installation verification failed: {e}")
                })?;
                Ok(format!("Verified user installation: {reference}"))
            }
            Operation::Launch => {
                if !["DISPLAY", "WAYLAND_DISPLAY"]
                    .iter()
                    .any(|name| env::var_os(name).is_some_and(|v| !v.is_empty()))
                {
                    return Err("Open a graphical Desktop Mode session to start the app.".into());
                }
                launch(name, &reference)
            }
            Operation::Remove => {
                flatpak::run(Scope::User, &["uninstall", "--noninteractive", &reference])?;
                Ok(format!(
                    "Removed user {name}. Settings and runtimes were kept."
                ))
            }
        }
    }
}

fn require_installed(id: &str, cancel: &AtomicBool) -> Result<(), String> {
    let mut cmd = Command::new("flatpak");
    cmd.args([
        "--user",
        "info",
        "--arch=x86_64",
        "--show-origin",
        id,
        "stable",
    ]);
    let origin = flatpak::read_cancellable(cmd, Duration::from_secs(8), cancel)
        .map_err(|e| format!("Could not verify user installation of stable x86-64 {id}: {e}"))?;
    if origin.trim() != "flathub" {
        return Err(format!(
            "The selected {id} installation did not come from Flathub."
        ));
    }
    Ok(())
}

fn launch(name: &str, reference: &str) -> Result<String, String> {
    let mut child = Command::new("flatpak")
        .args(["--user", "run", reference])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start {name}: {e}"))?;
    let deadline = Instant::now() + Duration::from_millis(400);
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(exit) if exit.success() => break,
            Some(exit) => return Err(format!("{name} could not start: {exit}")),
            None if Instant::now() >= deadline => {
                thread::spawn(move || {
                    let _ = child.wait();
                });
                break;
            }
            None => thread::sleep(Duration::from_millis(25)),
        }
    }
    Ok(format!("{name} launch requested. No host was specified."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cancellable_client_action_honors_the_flag_before_lookup() {
        if unsafe { libc::geteuid() } == 0 || !cfg!(target_arch = "x86_64") {
            return;
        }
        for op in [
            "anydesk-install",
            "anydesk-update",
            "krdc-install",
            "krdc-update",
        ] {
            let action = crate::actions::Action::parse(op, Scope::User, "").unwrap();
            assert!(action.can_cancel());
            let err = action.execute(&AtomicBool::new(true)).unwrap_err();
            assert!(err.contains("cancelled"), "{op}: {err}");
        }
    }
}
