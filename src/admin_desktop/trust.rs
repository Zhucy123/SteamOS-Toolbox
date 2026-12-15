//! Desktop-side gates. The privileged binary still validates every operation
//! and destination independently. There are no configurable search paths.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};
use steamdeck_toolbox::{hosts_system, system};

pub(super) const HELPER: &str = "/usr/lib/steamos-toolbox/steamos-toolbox-admin";
pub(super) const PKEXEC: &str = "/usr/bin/pkexec";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Block {
    Platform,
    User,
    Restricted,
    Helper,
    Broker,
    Hosts,
    NothingToClean,
    NoBackup,
}

impl Block {
    pub(super) fn reason(self, english: bool) -> &'static str {
        let (zh, en) = match self {
            Self::Platform => (
                "仅支持 x86_64 SteamOS。其他系统可使用导出功能。",
                "Requires x86_64 SteamOS. Draft export is separate.",
            ),
            Self::User => (
                "请使用普通用户启动桌面工具箱，不要以 root 运行。",
                "Open the desktop Toolbox as a regular user, never as root.",
            ),
            Self::Restricted => (
                "当前环境限制系统授权。请从 SteamOS 桌面直接启动工具箱。",
                "This session blocks elevation. Start the Toolbox directly from the SteamOS desktop.",
            ),
            Self::Helper => (
                "未找到可信的系统管理程序。请由管理员按 docs/desktop.md 安装同版本程序到 /usr/lib/steamos-toolbox/steamos-toolbox-admin。不会使用下载目录中的程序。",
                "Missing or unsafe system helper. Ask an administrator to deploy the matching build at /usr/lib/steamos-toolbox/steamos-toolbox-admin as described in docs/desktop.md. No download-folder fallback.",
            ),
            Self::Broker => (
                "无法核实系统的 /usr/bin/pkexec。请检查系统 polkit 和桌面授权服务。",
                "Cannot verify /usr/bin/pkexec. Check the system polkit package and desktop authentication agent.",
            ),
            Self::Hosts => (
                "无法安全读取 /etc/hosts 或备份状态。请检查挂载、权限和文件类型。",
                "Cannot safely inspect /etc/hosts or its backup state. Check mounts, permissions and file types.",
            ),
            Self::NothingToClean => (
                "当前 /etc/hosts 没有匹配的 Steam 域名，无需清理。",
                "No matching Steam aliases in /etc/hosts. Nothing to clean.",
            ),
            Self::NoBackup => (
                "未找到工具箱的系统 hosts 备份。导出的草稿不能用来覆盖系统文件。",
                "No Toolbox system hosts backup found. Draft exports cannot overwrite the system file.",
            ),
        };
        if english { en } else { zh }
    }
}

#[derive(PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
    ctime: (i64, i64),
}

// An update during review must prompt a fresh review, not a silent retry.
#[derive(PartialEq, Eq)]
pub(super) struct Review {
    helper: Identity,
    broker: Identity,
    pub(super) hosts: Option<hosts_system::Review>,
}

impl Review {
    pub(super) fn inspect(args: [&str; 2]) -> Result<Self, Block> {
        let host = system::inspect();
        if host.host_os != system::HostOs::SteamOs
            || !host.build_architecture.allows_platform_tools()
        {
            return Err(Block::Platform);
        }
        // SAFETY: credential and prctl state queries only; unused varargs are zero.
        unsafe {
            if libc::getuid() == 0
                || libc::geteuid() != libc::getuid()
                || libc::getegid() != libc::getgid()
            {
                return Err(Block::User);
            }
            if libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0usize, 0usize, 0usize, 0usize) != 0 {
                return Err(Block::Restricted);
            }
        }
        let hosts = if args[0] == "hosts" {
            let hosts = hosts_system::review().map_err(|_| Block::Hosts)?;
            if args[1] == "clean" && hosts.aliases == 0 {
                return Err(Block::NothingToClean);
            }
            if args[1] == "rollback" && !hosts.has_transaction {
                return Err(Block::NoBackup);
            }
            Some(hosts)
        } else {
            None
        };
        let root = Path::new("/");
        Ok(Self {
            helper: trusted(root, 0, 0, Path::new(HELPER), false).map_err(|_| Block::Helper)?,
            broker: trusted(root, 0, 0, Path::new(PKEXEC), true).map_err(|_| Block::Broker)?,
            hosts,
        })
    }

    #[cfg(test)]
    pub(super) fn fixture() -> Self {
        let identity = || Identity {
            device: 1,
            inode: 2,
            ctime: (3, 4),
        };
        Self {
            helper: identity(),
            broker: identity(),
            hosts: None,
        }
    }
}

fn unsafe_path() -> io::Error {
    io::Error::other("Untrusted executable or parent")
}

fn trusted(root: &Path, uid: u32, gid: u32, path: &Path, broker: bool) -> io::Result<Identity> {
    if !path.is_absolute() || !path.starts_with(root) || path.canonicalize()? != path {
        return Err(unsafe_path());
    }
    for parent in path.parent().ok_or_else(unsafe_path)?.ancestors() {
        let meta = fs::symlink_metadata(parent)?;
        if !meta.is_dir() || meta.uid() != uid || meta.gid() != gid || meta.mode() & 0o7022 != 0 {
            return Err(unsafe_path());
        }
        if parent == root {
            break;
        }
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != uid
        || meta.gid() != gid
        || !valid_mode(meta.mode(), broker)
        || has_capabilities(&file)
    {
        return Err(unsafe_path());
    }
    // Reject shell wrappers as well as non-x86_64 or non-executable ELF objects.
    let mut header = [0; 20];
    file.read_exact(&mut header)?;
    if &header[..7] != b"\x7fELF\x02\x01\x01"
        || !matches!(header[16..18], [2, 0] | [3, 0])
        || header[18..] != [62, 0]
    {
        return Err(unsafe_path());
    }
    Ok(Identity {
        device: meta.dev(),
        inode: meta.ino(),
        ctime: (meta.ctime(), meta.ctime_nsec()),
    })
}

fn valid_mode(mode: u32, broker: bool) -> bool {
    // The system broker must be setuid root. The helper must never be setuid.
    mode & 0o7022 == if broker { 0o4000 } else { 0 } && mode & 0o555 == 0o555
}

fn has_capabilities(file: &File) -> bool {
    // SAFETY: size-only query on an open fd; no buffer is passed.
    let result = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            c"security.capability".as_ptr(),
            std::ptr::null_mut(),
            0,
        )
    };
    result >= 0
        || !matches!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ENODATA | libc::ENOTSUP)
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn broker_and_helper_permissions_cannot_be_swapped() {
        assert!(valid_mode(0o4755, true) && valid_mode(0o755, false));
        assert!(!valid_mode(0o4755, false) && !valid_mode(0o755, true));
        for mode in [0o775, 0o777, 0o644, 0o2755, 0o4775, 0o6755] {
            assert!(!valid_mode(mode, false) && !valid_mode(mode, true));
        }
    }

    #[test]
    fn fixture_rejects_scripts_links_modified_ancestors_and_wrong_owners() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let (uid, gid) = (unsafe { libc::getuid() }, unsafe { libc::getgid() });
        let dir = root.join("trusted");
        fs::create_dir(&dir).unwrap();
        let exe = dir.join("helper");
        let check = |path: &Path| trusted(root, uid, gid, path, false);
        let set = |path: &Path, mode: u32| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
        };
        set(&dir, 0o755);
        fs::write(&exe, b"#!/bin/sh\nexit 0\n").unwrap();
        set(&exe, 0o755);
        assert!(check(&exe).is_err());
        let mut header = [0u8; 20];
        header[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        header[16..].copy_from_slice(&[3, 0, 62, 0]);
        fs::write(&exe, header).unwrap();
        assert!(check(&exe).is_ok());
        assert!(trusted(root, uid.wrapping_add(1), gid, &exe, false).is_err());
        assert!(trusted(root, uid, gid.wrapping_add(1), &exe, false).is_err());
        assert!(trusted(root, uid, gid, &exe, true).is_err());
        set(&exe, 0o775);
        assert!(check(&exe).is_err());
        set(&exe, 0o755);
        set(&dir, 0o777);
        assert!(check(&exe).is_err());
        set(&dir, 0o755);
        set(root, 0o770);
        assert!(check(&exe).is_err());
        set(root, 0o700);
        let alias = root.join("alias");
        symlink(&dir, &alias).unwrap();
        assert!(check(&alias.join("helper")).is_err());
        let link = root.join("link");
        symlink(&exe, &link).unwrap();
        assert!(check(&link).is_err());
        fs::hard_link(&exe, root.join("copy")).unwrap();
        assert!(check(&exe).is_err());
    }
}
