//! Manage the official Flathub LSFG-VK runtime extension for user-installed Steam.
use crate::{
    flatpak::{self, Scope},
    ntfs, ntfs_session,
};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::{fs, io, path::Path, process::Command, time::Duration};

const STEAM: &str = "com.valvesoftware.Steam";
const ID: &str = "org.freedesktop.Platform.VulkanLayer.lsfgvk";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Branch {
    V24,
    V25,
}

impl Branch {
    fn parse(s: &str) -> std::result::Result<Self, &'static str> {
        match s {
            "24.08" => Ok(Self::V24),
            "25.08" => Ok(Self::V25),
            _ => Err("Choose a supported Flatpak runtime: 24.08 or 25.08."),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::V24 => "24.08",
            Self::V25 => "25.08",
        }
    }

    fn runtime(text: &str) -> std::result::Result<Self, &'static str> {
        let value = text.trim().strip_prefix("runtime/").unwrap_or(text.trim());
        let branch = value
            .strip_prefix("org.freedesktop.Platform/x86_64/")
            .ok_or("The current Flatpak Steam runtime is not supported.")?;
        Self::parse(branch)
    }

    fn reference(self) -> String {
        format!("runtime/{ID}/x86_64/{}", self.name())
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Request {
    Install,
    Remove24,
    Remove25,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> std::result::Result<Self, &'static str> {
        match (op, target) {
            ("lsfg-flatpak-install", "" | "auto") => Ok(Self::Install),
            ("lsfg-flatpak-remove", "24.08") => Ok(Self::Remove24),
            ("lsfg-flatpak-remove", "25.08") => Ok(Self::Remove25),
            _ => Err("Choose auto for install, or specify the exact 24.08/25.08 branch to remove."),
        }
    }

    pub fn describe(self, en: bool) -> String {
        match (self, en) {
            (Self::Install, true) => "Install the signed Flathub LSFG-VK graphics extension matching user-installed Flatpak Steam. It does not buy or install Lossless Scaling, set game options or install a Decky plugin.".into(),
            (Self::Install, false) => "为当前用户的 Flatpak Steam 安装匹配其运行时的 Flathub 签名 LSFG-VK 图形扩展。不购买或安装 Lossless Scaling，不改游戏设置，不安装 Decky 插件。".into(),
            (_, true) => format!("Remove only the exact Toolbox-installed LSFG-VK extension ({}) from the current user's Flatpak installation. Keep any game and profile data.", self.remove_branch().unwrap().name()),
            (_, false) => format!("只卸载当前用户范围由工具箱安装且匹配记录的 LSFG-VK 扩展（{}）。保留游戏和配置。", self.remove_branch().unwrap().name()),
        }
    }

    fn remove_branch(self) -> Option<Branch> {
        match self {
            Self::Install => None,
            Self::Remove24 => Some(Branch::V24),
            Self::Remove25 => Some(Branch::V25),
        }
    }

    pub fn execute(self) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 || !cfg!(target_arch = "x86_64") {
            return Err(io::Error::other("Use the regular desktop user on x86_64."));
        }
        crate::safe_fs::require_steam_closed()?;
        let dir = ntfs::draft_root(&ntfs::user_home()?, uid)?;
        let _lock = ntfs_session::lock(&dir.join("lsfg-flatpak.lock"), uid)?;
        self.apply(&Flatpak, &dir)
    }

    fn apply(self, api: &impl Manager, dir: &Path) -> io::Result<String> {
        let branch = match self.remove_branch() {
            Some(branch) => branch,
            None => api.steam_branch()?,
        };
        let reference = branch.reference();
        let record = dir.join(format!("lsfg-flatpak-{}.json", branch.name()));
        let deployed = api.installed(branch)?;
        if self.remove_branch().is_none() {
            api.official()?;
            if deployed {
                return Err(io::Error::other(
                    "This LSFG-VK branch is already installed. Toolbox will not replace or adopt it.",
                ));
            }
            let expected = Receipt {
                branch,
                commit: api.remote_commit(branch)?,
                committed: false,
            };
            if !valid_commit(&expected.commit) {
                return Err(io::Error::other("Flathub returned an invalid commit ID."));
            }
            match read_receipt(&record)? {
                Some(old) if old != expected => {
                    return Err(io::Error::other(
                        "A prior record exists for a different installation. Inspect Flatpak before changing it.",
                    ));
                }
                Some(_) => {}
                None => ntfs::new_file(
                    dir,
                    record.file_name().unwrap().to_str().unwrap(),
                    &serde_json::to_vec(&expected).map_err(io::Error::other)?,
                )?,
            }
            api.install(branch)?;
            if !api.installed(branch)?
                || api.commit(branch)? != expected.commit
                || api.origin(branch)? != "flathub"
            {
                return Err(io::Error::other(
                    "Deployment could not be verified; the pending receipt was kept. Do not retry until the state is understood.",
                ));
            }
            let finalized = Receipt {
                committed: true,
                ..expected
            };
            let mut stage = tempfile::NamedTempFile::new_in(dir)?;
            stage.write_all(&serde_json::to_vec(&finalized).map_err(io::Error::other)?)?;
            stage.as_file().sync_all()?;
            stage.persist(&record).map_err(|e| e.error)?;
            Ok(format!(
                "{reference} installed; restart Steam. Use your own Lossless Scaling installation and configure the layer separately."
            ))
        } else {
            let expected = read_receipt(&record)?.ok_or_else(|| {
                io::Error::other("This Flatpak branch has no Toolbox installation receipt.")
            })?;
            if expected.branch != branch
                || !expected.committed
                || !valid_commit(&expected.commit)
                || !deployed
                || api.origin(branch)? != "flathub"
                || api.commit(branch)? != expected.commit
            {
                return Err(io::Error::other(
                    "The exact Toolbox deployment is absent or changed; nothing was removed.",
                ));
            }
            api.remove(branch)?;
            if api.installed(branch)? {
                return Err(io::Error::other(
                    "Removal could not be verified; receipt retained.",
                ));
            }
            fs::remove_file(record)?;
            Ok(format!(
                "{reference} removed; game data and Steam settings were not changed."
            ))
        }
    }
}

fn valid_commit(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Receipt {
    branch: Branch,
    commit: String,
    committed: bool,
}

fn read_receipt(path: &Path) -> io::Result<Option<Receipt>> {
    match ntfs::read_plain(path, 1024) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

trait Manager {
    fn steam_branch(&self) -> io::Result<Branch>;
    fn official(&self) -> io::Result<()>;
    fn installed(&self, branch: Branch) -> io::Result<bool>;
    fn remote_commit(&self, branch: Branch) -> io::Result<String>;
    fn commit(&self, branch: Branch) -> io::Result<String>;
    fn origin(&self, branch: Branch) -> io::Result<String>;
    fn install(&self, branch: Branch) -> io::Result<()>;
    fn remove(&self, branch: Branch) -> io::Result<()>;
}

struct Flatpak;
fn columns(args: &[&str]) -> io::Result<String> {
    let mut command = Command::new("flatpak");
    command.arg("--user").args(args);
    flatpak::read_columns(command, Duration::from_secs(30)).map(|s| s.trim().to_owned())
}

impl Manager for Flatpak {
    fn steam_branch(&self) -> io::Result<Branch> {
        Branch::runtime(&columns(&["info", "--show-runtime", STEAM])?).map_err(io::Error::other)
    }
    fn official(&self) -> io::Result<()> {
        flatpak::require_official_flathub(Scope::User).map_err(io::Error::other)
    }
    fn installed(&self, branch: Branch) -> io::Result<bool> {
        let wanted = branch.reference();
        let short = wanted.trim_start_matches("runtime/");
        Ok(columns(&["list", "--runtime", "--columns=ref"])?
            .lines()
            .any(|line| matches!(line.trim(), v if v == wanted || v == short)))
    }
    fn remote_commit(&self, branch: Branch) -> io::Result<String> {
        columns(&[
            "remote-info",
            "--show-commit",
            "flathub",
            &branch.reference(),
        ])
    }
    fn commit(&self, branch: Branch) -> io::Result<String> {
        columns(&["info", "--show-commit", &branch.reference()])
    }
    fn origin(&self, branch: Branch) -> io::Result<String> {
        columns(&["info", "--show-origin", &branch.reference()])
    }
    fn install(&self, branch: Branch) -> io::Result<()> {
        flatpak::run(
            Scope::User,
            &[
                "install",
                "--noninteractive",
                "flathub",
                &branch.reference(),
            ],
        )
        .map_err(io::Error::other)
    }
    fn remove(&self, branch: Branch) -> io::Result<()> {
        flatpak::run(
            Scope::User,
            &["uninstall", "--noninteractive", &branch.reference()],
        )
        .map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    struct Fake {
        present: Cell<bool>,
        fail_install: Cell<bool>,
        hex: RefCell<String>,
        calls: RefCell<Vec<(Branch, bool)>>,
    }
    impl Fake {
        fn new() -> Self {
            Self {
                present: Cell::new(false),
                fail_install: Cell::new(false),
                hex: RefCell::new("a".repeat(64)),
                calls: RefCell::new(vec![]),
            }
        }
    }
    impl Manager for Fake {
        fn steam_branch(&self) -> io::Result<Branch> {
            Ok(Branch::V25)
        }
        fn official(&self) -> io::Result<()> {
            Ok(())
        }
        fn installed(&self, branch: Branch) -> io::Result<bool> {
            Ok(branch == Branch::V25 && self.present.get())
        }
        fn remote_commit(&self, _: Branch) -> io::Result<String> {
            Ok("a".repeat(64))
        }
        fn commit(&self, _: Branch) -> io::Result<String> {
            Ok(self.hex.borrow().clone())
        }
        fn origin(&self, _: Branch) -> io::Result<String> {
            Ok("flathub".into())
        }
        fn install(&self, branch: Branch) -> io::Result<()> {
            self.calls.borrow_mut().push((branch, true));
            if self.fail_install.get() {
                return Err(io::Error::other("denied"));
            }
            self.present.set(true);
            Ok(())
        }
        fn remove(&self, branch: Branch) -> io::Result<()> {
            self.calls.borrow_mut().push((branch, false));
            self.present.set(false);
            Ok(())
        }
    }

    #[test]
    fn exact_runtime_match_and_user_managed_lifecycle() {
        assert_eq!(
            Branch::runtime("runtime/org.freedesktop.Platform/x86_64/25.08\n").unwrap(),
            Branch::V25
        );
        assert!(Branch::runtime("org.freedesktop.Platform/aarch64/25.08").is_err());
        assert!(Branch::runtime("org.freedesktop.Platform/x86_64/23.08").is_err());
        let folder = tempfile::tempdir().unwrap();
        let api = Fake::new();
        Request::Install.apply(&api, folder.path()).unwrap();
        assert!(Request::Remove24.apply(&api, folder.path()).is_err());
        assert!(Request::Install.apply(&api, folder.path()).is_err());
        api.hex.replace("b".repeat(64));
        assert!(Request::Remove25.apply(&api, folder.path()).is_err());
        api.hex.replace("a".repeat(64));
        Request::Remove25.apply(&api, folder.path()).unwrap();
        assert_eq!(
            *api.calls.borrow(),
            [(Branch::V25, true), (Branch::V25, false)]
        );
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn failed_install_pending_record_does_not_adopt_other_deployment() {
        let folder = tempfile::tempdir().unwrap();
        let api = Fake::new();
        api.fail_install.set(true);
        assert!(Request::Install.apply(&api, folder.path()).is_err());
        api.present.set(true);
        assert!(Request::Remove25.apply(&api, folder.path()).is_err());
        assert_eq!(*api.calls.borrow(), [(Branch::V25, true)]);
    }
}
