//! Fixed, reversible system settings, not a privileged command runner.
use crate::{hosts_system, system, zram::Profile, zram_system};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
};

pub const HELPER: &str = "/var/lib/steamos-toolbox-classic/steamos-toolbox-classic-admin";
const PKEXEC: &str = "/usr/bin/pkexec";

#[derive(Clone, Copy)]
pub enum Setting {
    Hosts(hosts_system::Operation),
    Zram(zram_system::Operation),
}

impl Setting {
    pub fn parse(key: &str) -> Result<Self, &'static str> {
        use zram_system::Operation::*;
        Ok(match key {
            "hosts-clean" => Self::Hosts(hosts_system::Operation::Clean),
            "hosts-rollback" => Self::Hosts(hosts_system::Operation::Rollback),
            "zram-2g" => Self::Zram(Set(Profile::Conservative)),
            "zram-4g" => Self::Zram(Set(Profile::Balanced)),
            "zram-init-2g" => Self::Zram(Bootstrap(Profile::Conservative)),
            "zram-init-4g" => Self::Zram(Bootstrap(Profile::Balanced)),
            "zram-rollback" => Self::Zram(Rollback),
            "zram-restore" => Self::Zram(Restore),
            _ => return Err("Unsupported system setting."),
        })
    }

    pub fn plan(self, en: bool) -> String {
        let text = match self {
            Self::Hosts(action) => action.describe().to_owned(),
            Self::Zram(action) => action.describe(),
        };
        let note = if en {
            "Requires the verified, administrator-installed helper below and the system authorization dialog. The desktop program never obtains your password."
        } else {
            "仅在管理员已安装以下可信助手时可执行。系统将独立询问授权，工具箱不接触密码。ZRAM 配置仅在日后启动时生效，不重启服务；hosts 只处理旧 Steam 别名并保留回退。"
        };
        format!("{note}\n{HELPER}\n\n{text}")
    }

    pub fn apply(self) -> io::Result<()> {
        if unsafe { libc::geteuid() } != 0 || system::inspect().host_os != system::HostOs::SteamOs {
            return Err(io::Error::other(
                "Requires administrator authorization on SteamOS.",
            ));
        }
        match self {
            Self::Hosts(action) => action.apply().map(|_| ()),
            Self::Zram(action) => action.apply(),
        }
    }
}

fn trusted(path: &Path) -> io::Result<()> {
    for p in path.ancestors() {
        let meta = fs::symlink_metadata(p)?;
        let correct_type = if p == path {
            meta.is_file() && meta.mode() & 0o111 != 0
        } else {
            meta.is_dir()
        };
        if !correct_type || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "Expected a protected, administrator-owned path.",
            ));
        }
    }
    Ok(())
}

pub fn authorize(key: &str) -> io::Result<String> {
    Setting::parse(key).map_err(io::Error::other)?;
    if unsafe { libc::geteuid() } == 0 || system::inspect().host_os != system::HostOs::SteamOs {
        return Err(io::Error::other(
            "Run Classic as a desktop user on SteamOS.",
        ));
    }
    trusted(Path::new(HELPER)).map_err(|e| io::Error::other(format!("{HELPER}: {e}")))?;
    trusted(Path::new(PKEXEC))?;
    // Never offer the text-based authentication fallback or pass stdin from GTK.
    let status = Command::new(PKEXEC)
        .args(["--disable-internal-agent", HELPER, key, "--apply"])
        .stdin(Stdio::null())
        .status()?;
    match status.code() {
        Some(0) => Ok(String::new()),
        Some(126) => Err(io::Error::other("已取消授权 / Authorization cancelled.")),
        Some(127) => Err(io::Error::other(
            "未获授权，请检查桌面认证代理 / Authorization unavailable.",
        )),
        _ => Err(io::Error::other("System settings helper did not complete.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_enumerated_settings_have_plans() {
        for key in [
            "hosts-clean",
            "hosts-rollback",
            "zram-2g",
            "zram-init-4g",
            "zram-restore",
        ] {
            assert!(Setting::parse(key).unwrap().plan(false).contains(HELPER));
        }
        for key in [
            "--apply",
            "/bin/sh",
            "hosts-clean x",
            "zram-16g",
            "clover-order",
        ] {
            assert!(Setting::parse(key).is_err());
        }
    }
}
