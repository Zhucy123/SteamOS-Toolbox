//! First-time file-only Clover installation. Never installs fallback boot
//! files, changes a firmware variable, replaces an existing entry, or reboots.
use super::{Request, drafts, file, firmware, live, private, release, snapshot};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

mod replace;

const LOADER: &str = "CLOVERX64.efi";
const CONFIG: &str = "config.plist";
const MARKER: &str = "toolbox-install-id.txt";
const RECEIPT: &str = "install-v1.json";
const VENDOR_INSTALL_PREFIX: &str = "clover-vinstall-";
const RESTORE_PREFIX: &str = "clover-restore-";
const RESTORE_RECEIPT: &str = "restored-tree-v1.json";
const LOADER_RECEIPT: &str = "loader-change-v1.json";
const PREVIOUS: &str = "previous-loader.efi";
const CURRENT: &str = "updated-loader.efi";
const LOADER_CAP: u64 = 2 * 1024 * 1024;
const SECURE_BOOT: &str = "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";

#[derive(Clone, Debug)]
pub enum Operation {
    Install {
        mount: &'static str,
        release: String,
        backup: String,
    },
    RestoreMissing {
        mount: &'static str,
        clover: String,
        baseline: String,
        vendor: bool,
    },
    ParkRestored {
        mount: &'static str,
        receipt: String,
        vendor: bool,
    },
    Primary {
        mount: &'static str,
        partition: String,
        selection: PrimarySelection,
    },
    ReplaceTree {
        mount: &'static str,
        source: String,
        baseline: String,
    },
    RollbackTree {
        mount: &'static str,
        receipt: String,
    },
    RecoverTree {
        mount: &'static str,
        receipt: String,
    },
    Update {
        mount: &'static str,
        release: String,
        backup: String,
    },
    UndoUpdate {
        mount: &'static str,
        receipt: String,
    },
    Rollback {
        mount: &'static str,
        receipt: String,
    },
}

#[derive(Clone, Debug)]
pub enum PrimarySelection {
    Reinstall { source: String, baseline: String },
    Rollback { receipt: String },
}

fn local_id(value: &str, prefix: &str) -> Result<String, &'static str> {
    value
        .strip_prefix(prefix)
        .filter(|s| (5..=24).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric()))
        .map(|_| value.to_owned())
        .ok_or("Use the exact Toolbox folder name, not an arbitrary path.")
}

impl Operation {
    pub(super) fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        let args = target.split('|').collect::<Vec<_>>();
        match (op, args.as_slice()) {
            ("clover-install-new", [mount, release, backup]) => Ok(Self::Install {
                mount: Request::standard(mount)?,
                release: local_id(release, "clover-release-")?,
                backup: local_id(backup, "esp-files-")?,
            }),
            ("clover-restore-missing", [mount, clover, baseline]) => Ok(Self::RestoreMissing {
                mount: Request::standard(mount)?,
                clover: local_id(clover, "clover-")?,
                baseline: local_id(baseline, "esp-files-")?,
                vendor: false,
            }),
            ("clover-vendor-install-new", [mount, candidate, baseline]) => {
                Ok(Self::RestoreMissing {
                    mount: Request::standard(mount)?,
                    clover: local_id(candidate, super::vendor_tree::CANDIDATE_PREFIX)?,
                    baseline: local_id(baseline, "esp-files-")?,
                    vendor: true,
                })
            }
            ("clover-restore-park", [mount, receipt]) => Ok(Self::ParkRestored {
                mount: Request::standard(mount)?,
                receipt: local_id(receipt, RESTORE_PREFIX)?,
                vendor: false,
            }),
            ("clover-vendor-install-park", [mount, receipt]) => Ok(Self::ParkRestored {
                mount: Request::standard(mount)?,
                receipt: local_id(receipt, VENDOR_INSTALL_PREFIX)?,
                vendor: true,
            }),
            ("clover-primary-reinstall", [mount, part, source, baseline])
                if firmware::valid_guid(part) =>
            {
                Ok(Self::Primary {
                    mount: Request::standard(mount)?,
                    partition: part.to_ascii_lowercase(),
                    selection: PrimarySelection::Reinstall {
                        source: local_id(source, super::vendor_tree::CANDIDATE_PREFIX)?,
                        baseline: local_id(baseline, "esp-files-")?,
                    },
                })
            }
            ("clover-primary-rollback", [mount, part, receipt]) if firmware::valid_guid(part) => {
                Ok(Self::Primary {
                    mount: Request::standard(mount)?,
                    partition: part.to_ascii_lowercase(),
                    selection: PrimarySelection::Rollback {
                        receipt: local_id(receipt, "clover-primary-")?,
                    },
                })
            }
            ("clover-primary-reinstall" | "clover-primary-rollback", _) => Err(
                "Use MOUNT|PARTUUID|clover-vendor-ID|esp-files-ID or MOUNT|PARTUUID|clover-primary-ID.",
            ),
            ("clover-tree-replace", [mount, source, baseline]) => Ok(Self::ReplaceTree {
                mount: Request::standard(mount)?,
                source: local_id(source, "clover-")
                    .or_else(|_| local_id(source, super::vendor_tree::CANDIDATE_PREFIX))?,
                baseline: local_id(baseline, "esp-files-")?,
            }),
            ("clover-tree-rollback", [mount, receipt]) => Ok(Self::RollbackTree {
                mount: Request::standard(mount)?,
                receipt: local_id(receipt, "clover-tree-")?,
            }),
            ("clover-tree-recover", [mount, receipt]) => Ok(Self::RecoverTree {
                mount: Request::standard(mount)?,
                receipt: local_id(receipt, "clover-tree-")?,
            }),
            ("clover-loader-update", [mount, release, backup]) => Ok(Self::Update {
                mount: Request::standard(mount)?,
                release: local_id(release, "clover-release-")?,
                backup: local_id(backup, "esp-files-")?,
            }),
            ("clover-loader-rollback", [mount, receipt]) => Ok(Self::UndoUpdate {
                mount: Request::standard(mount)?,
                receipt: local_id(receipt, "clover-loader-")?,
            }),
            ("clover-install-rollback", [mount, receipt]) => Ok(Self::Rollback {
                mount: Request::standard(mount)?,
                receipt: local_id(receipt, "clover-install-")?,
            }),
            _ => Err(
                "Use /esp|clover-release-ID|esp-files-ID, /esp|clover-ID|esp-files-ID, /esp|clover-vendor-ID|esp-files-ID, or the appropriate /esp|clover-install-ID, clover-restore-ID, or clover-loader-ID receipt.",
            ),
        }
    }
    pub(super) fn describe(&self, en: bool) -> String {
        let mut text = self.description(en);
        // Make the exact local inputs visible before confirming any write.
        // Vendor and primary descriptions already include their identifiers.
        let inputs = match self {
            Self::Install {
                release, backup, ..
            }
            | Self::Update {
                release, backup, ..
            } => {
                format!("{release} · {backup}")
            }
            Self::RestoreMissing {
                clover: source,
                baseline,
                vendor: false,
                ..
            }
            | Self::ReplaceTree {
                source, baseline, ..
            } => format!("{source} · {baseline}"),
            Self::ParkRestored {
                receipt,
                vendor: false,
                ..
            }
            | Self::RollbackTree { receipt, .. }
            | Self::RecoverTree { receipt, .. }
            | Self::UndoUpdate { receipt, .. }
            | Self::Rollback { receipt, .. } => receipt.clone(),
            Self::Primary { .. }
            | Self::ParkRestored { vendor: true, .. }
            | Self::RestoreMissing { vendor: true, .. } => return text,
        };
        text.push('\n');
        text.push_str(&inputs);
        text
    }

    fn description(&self, en: bool) -> String {
        match (self, en) {
            (Self::Install { mount, .. }, true) => format!(
                "Install only the verified Clover loader and minimum config into a new EFI/CLOVER directory at {mount}. Requires a matching whole-ESP backup, writable VFAT, and Secure Boot reported off. No fallback loader or boot order changes."
            ),
            (Self::Install { mount, .. }, false) => format!(
                "在 {mount} 新建 EFI/CLOVER，仅写入已校验的引导文件和配置。需要完整备份、可写分区及关闭安全启动。不会覆盖已有文件或修改启动顺序。"
            ),
            (
                Self::RestoreMissing {
                    mount,
                    clover,
                    baseline,
                    vendor: true,
                },
                true,
            ) => format!(
                "Install candidate {clover} into absent EFI/CLOVER on secondary ESP {mount}, using whole-ESP backup {baseline}. Requires Secure Boot off and independent SteamOS boot. No fallback or firmware changes."
            ),
            (
                Self::RestoreMissing {
                    mount,
                    clover,
                    baseline,
                    vendor: true,
                },
                false,
            ) => format!(
                "将官方候选 {clover} 新装到次要 EFI 分区 {mount}，核对分区备份 {baseline}。要求 EFI/CLOVER 不存在、安全启动关闭且从另一分区启动 SteamOS。不改固件或备用启动入口。"
            ),
            (
                Self::ParkRestored {
                    mount,
                    receipt,
                    vendor: true,
                },
                true,
            ) => format!(
                "Use {receipt} to park only the unchanged official installation on secondary ESP {mount}. After a remount or restart this also requires matching GPT and FAT IDs, unchanged other files, and independent SteamOS boot. No firmware settings change."
            ),
            (
                Self::ParkRestored {
                    mount,
                    receipt,
                    vendor: true,
                },
                false,
            ) => format!(
                "凭 {receipt} 只移出次要 EFI（{mount}）上未改动的官方 Clover。重挂载或重启后仍需 GPT 和 FAT 标识、其他文件一致，且从另一分区启动 SteamOS。保留文件，不改固件。"
            ),
            (Self::RestoreMissing { mount, .. }, true) => format!(
                "Restore the full directory from your own trusted Clover backup into missing EFI/CLOVER at {mount}. Requires a current whole-ESP backup and Secure Boot off. No overwrite, raw disk write, or firmware changes."
            ),
            (Self::RestoreMissing { mount, .. }, false) => format!(
                "将你自己的可信 Clover 完整备份恢复到 {mount} 尚不存在的 EFI/CLOVER。需要当前 EFI 分区完整备份且安全启动关闭。不覆盖、不写磁盘扇区、不改固件。"
            ),
            (Self::ParkRestored { mount, .. }, true) => format!(
                "Park only the unchanged directory created by the selected Clover restoration at {mount}. Requires the original boot and mount. Keeps the parked files on the ESP and may make Clover temporarily unavailable. No firmware changes."
            ),
            (Self::ParkRestored { mount, .. }, false) => format!(
                "只移出本次启动、同一挂载中由所选恢复记录创建且未改动的 Clover 目录（{mount}）。文件仍保留在 EFI 分区，此操作可能暂时使 Clover 无法启动；不改固件。"
            ),
            (
                Self::Primary {
                    mount,
                    partition,
                    selection,
                },
                _,
            ) => {
                let action = match (selection, en) {
                    (PrimarySelection::Reinstall { source, baseline }, true) => {
                        format!("Reinstall {source} using whole-ESP backup {baseline}")
                    }
                    (PrimarySelection::Reinstall { source, baseline }, false) => {
                        format!("使用全分区备份 {baseline} 校验后重装 {source}")
                    }
                    (PrimarySelection::Rollback { receipt }, true) => {
                        format!("Restore the previous Clover tree recorded by {receipt}")
                    }
                    (PrimarySelection::Rollback { receipt }, false) => {
                        format!("使用记录 {receipt} 回退整个 Clover 目录")
                    }
                };
                if en {
                    format!(
                        "{action} on the primary ESP {mount} ({partition}). Exchange only EFI/CLOVER, retaining both versions. Requires direct SteamOS boot first in BootOrder. No firmware changes. A power failure could damage the boot filesystem."
                    )
                } else {
                    format!(
                        "主 EFI 分区 {mount}（{partition}）：{action}。仅交换 EFI/CLOVER，保留两份文件。要求直接从首位 SteamOS 项启动。不改固件。断电可能损坏引导分区。"
                    )
                }
            }
            (Self::ReplaceTree { mount, .. }, true) => format!(
                "Replace the entire Clover directory on secondary ESP {mount} with your verified local backup or official menu-only candidate. Keep the previous tree, require a matching whole-ESP backup and independent SteamOS boot. No firmware changes; interruption may require recovery."
            ),
            (Self::ReplaceTree { mount, .. }, false) => format!(
                "仅在次要 EFI 分区 {mount} 用已核验的本地备份或官方手动菜单候选替换整个 Clover 目录，保留旧目录。需要当前全分区备份与另一分区的 SteamOS 启动证据。不改固件，中断可能需要恢复。"
            ),
            (Self::RecoverTree { mount, .. }, true) => format!(
                "Recover the verified old Clover tree on secondary ESP {mount} after a remount. Requires the recorded GPT and FAT IDs, unchanged unrelated files, and independent SteamOS boot. No firmware changes."
            ),
            (Self::RecoverTree { mount, .. }, false) => format!(
                "在重新挂载后恢复次要 EFI 分区 {mount} 上的旧 Clover 目录。要求 GPT 和 FAT 标识、其他文件与记录一致，且从另一分区启动 SteamOS。不改固件。"
            ),
            (Self::RollbackTree { mount, .. }, true) => format!(
                "Restore the archived Clover directory on secondary ESP {mount} without overwriting other data. Requires the original boot and mount and unchanged exact transaction files."
            ),
            (Self::RollbackTree { mount, .. }, false) => format!(
                "将已保存的 Clover 旧目录恢复到次要 EFI 分区 {mount} 的原位置，不覆盖其他数据。要求原启动、原挂载及文件完整。"
            ),
            (Self::Update { mount, .. }, true) => format!(
                "Replace only the exact official Clover 5175 x86-64 loader with the verified 5176 loader at {mount}. Requires a matching whole-ESP backup and Secure Boot off. No other files, firmware settings, or boot order change."
            ),
            (Self::Update { mount, .. }, false) => format!(
                "在 {mount} 只将官方 Clover 5175 x86-64 引导文件替换成已校验的 5176。需要匹配的 EFI 完整备份和已关闭的安全启动。不改其他文件或启动顺序。"
            ),
            (Self::UndoUpdate { mount, .. }, true) => format!(
                "Restore only the previous verified Clover 5175 loader at {mount}. Across mounts or boots require the same confirmed GPT and FAT identifiers and an unchanged ESP file tree."
            ),
            (Self::UndoUpdate { mount, .. }, false) => {
                format!(
                    "仅在引导文件仍匹配时恢复官方 5175（{mount}）。跨挂载或重启还需 GPT、FAT 标识及完整文件树一致。"
                )
            }
            (Self::Rollback { mount, .. }, true) => format!(
                "Remove only this exact Toolbox Clover installation at {mount} on the same boot and mount. Refuses changed files. Does not modify boot entries or other loaders."
            ),
            (Self::Rollback { mount, .. }, false) => format!(
                "只撤销本次启动和挂载中在 {mount} 进行的文件安装。拒绝改动过的文件。不修改启动项或其他引导文件。"
            ),
        }
    }
    pub(super) fn run(&self, home: &Path, uid: u32) -> io::Result<PathBuf> {
        let mount = match self {
            Self::Install { mount, .. }
            | Self::RestoreMissing { mount, .. }
            | Self::ParkRestored { mount, .. }
            | Self::Primary { mount, .. }
            | Self::ReplaceTree { mount, .. }
            | Self::RollbackTree { mount, .. }
            | Self::RecoverTree { mount, .. }
            | Self::Update { mount, .. }
            | Self::UndoUpdate { mount, .. }
            | Self::Rollback { mount, .. } => Path::new(mount),
        };
        let esp = snapshot::esp_root(mount)?;
        require_writable(&esp)?;
        let efi = snapshot::named_dir(&esp, "EFI")?;
        if unsafe { libc::flock(efi.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::other("Another Toolbox EFI operation is active."));
        }
        let identity = identity(mount, &esp)?;
        let root = drafts(home, uid)?;
        if esp.metadata()?.dev() == fs::metadata(&root)?.dev() {
            return Err(io::Error::other(
                "Clover data and its recovery record must be stored outside the EFI partition.",
            ));
        }
        match self {
            Self::Install {
                release, backup, ..
            } => {
                secure_boot_off()?;
                install(mount, &esp, &efi, &root, uid, release, backup, identity)
            }
            Self::RestoreMissing {
                clover,
                baseline,
                vendor,
                ..
            } => {
                secure_boot_off()?;
                restore_missing_inner(
                    &efi,
                    &root,
                    uid,
                    clover,
                    baseline,
                    identity,
                    *vendor,
                    || {
                        if *vendor {
                            replace::secondary_only(&esp)
                        } else {
                            Ok(())
                        }
                    },
                )
            }
            Self::ParkRestored {
                receipt, vendor, ..
            } => park_restored_inner(&efi, &root.join(receipt), uid, identity, *vendor, || {
                if *vendor {
                    replace::secondary_only(&esp)
                } else {
                    Ok(())
                }
            }),
            Self::Primary {
                partition,
                selection,
                ..
            } => replace::primary(&esp, &efi, &root, uid, identity, partition, selection),
            Self::ReplaceTree {
                source, baseline, ..
            } => {
                secure_boot_off()?;
                replace::secondary_only(&esp)?;
                replace::replace(&esp, &efi, &root, uid, source, baseline, identity, || {
                    replace::secondary_only(&esp)
                })
            }
            Self::RollbackTree { receipt, .. } => {
                replace::secondary_only(&esp)?;
                replace::rollback(&efi, &root.join(receipt), uid, identity)
            }
            Self::RecoverTree { receipt, .. } => {
                replace::recover(&esp, &efi, &root.join(receipt), uid, identity, || {
                    replace::secondary_only(&esp)
                })
            }
            Self::Update {
                release, backup, ..
            } => {
                secure_boot_off()?;
                update_loader(&esp, &efi, &root, uid, release, backup, identity)
            }
            Self::UndoUpdate { receipt, .. } => {
                secure_boot_off()?;
                undo_loader(&efi, &root.join(receipt), uid, identity)
            }
            Self::Rollback { receipt, .. } => undo(&efi, &root.join(receipt), uid, identity),
        }
    }
}

/// Advisory desktop target detection; apply repeats all authoritative checks.
pub(super) fn target(mount: &'static str) -> io::Result<super::InstallTarget> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(invalid());
    }
    let path = Path::new(mount);
    let esp = snapshot::esp_root(path)?;
    require_writable(&esp)?;
    let efi = snapshot::named_dir(&esp, "EFI")?;
    if unsafe {
        libc::faccessat(
            efi.as_raw_fd(),
            c".".as_ptr(),
            libc::W_OK | libc::X_OK,
            libc::AT_EACCESS,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let secondary = replace::secondary_only(&esp).is_ok();
    // Failure to prove a secondary ESP must never be interpreted as proof
    // of a primary ESP. Use the same independent guard as the exchange.
    let primary_partition = if secondary {
        None
    } else {
        let primary = || -> io::Result<String> {
            let partition = firmware::stable_esp(&esp)?.partition;
            replace::primary_guard(&esp, &efi, &identity(path, &esp)?, &partition)?;
            Ok(partition)
        };
        primary().ok()
    };
    Ok(super::InstallTarget {
        mount,
        secondary,
        primary_partition,
    })
}

fn invalid() -> io::Error {
    io::Error::other(
        "Clover files or the exact installation record changed; no existing Clover tree was removed.",
    )
}

fn read_small(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(invalid());
    }
    let mut result = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut result)?;
    if result.len() > max {
        return Err(invalid());
    }
    Ok(result)
}

pub(super) fn secure_boot_off() -> io::Result<()> {
    let dir = Path::new("/sys/firmware/efi/efivars");
    let gate = || {
        io::Error::other(
            "Install only when the running UEFI system reports Secure Boot off. Toolbox never changes it.",
        )
    };
    let f = snapshot::open_dir(dir).map_err(|_| gate())?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(f.as_raw_fd(), stat.as_mut_ptr()) } != 0
        || unsafe { stat.assume_init() }.f_type as u64 != 0xde5e81e4
    {
        return Err(gate());
    }
    let data = read_small(&snapshot::fd_path(&f).join(SECURE_BOOT), 5).map_err(|_| gate())?;
    if !disabled_flag(&data) {
        return Err(gate());
    }
    Ok(())
}

fn disabled_flag(data: &[u8]) -> bool {
    data.len() == 5 && data[4] == 0 && u32::from_le_bytes(data[..4].try_into().unwrap()) & 6 == 6
}

fn require_writable(esp: &File) -> io::Result<()> {
    let mut b = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::fstatvfs(esp.as_raw_fd(), b.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { b.assume_init() }.f_flag & libc::ST_RDONLY != 0 {
        return Err(io::Error::other(
            "This EFI mount is read-only. Toolbox does not remount it.",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    mount: PathBuf,
    device: u64,
    mount_id: u64,
    boot: String,
}
fn identity(mount: &Path, esp: &File) -> io::Result<Identity> {
    let id = fs::read_to_string(format!("/proc/self/fdinfo/{}", esp.as_raw_fd()))?
        .lines()
        .find_map(|l| l.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(invalid)?;
    let boot = std::str::from_utf8(&read_small(
        Path::new("/proc/sys/kernel/random/boot_id"),
        64,
    )?)
    .map_err(io::Error::other)?
    .trim()
    .to_owned();
    if boot.len() != 36 || !boot.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return Err(invalid());
    }
    Ok(Identity {
        mount: mount.to_owned(),
        device: esp.metadata()?.dev(),
        mount_id: id,
        boot,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: String,
    identity: Identity,
    release: String,
    backup: String,
}

fn install(
    mount: &Path,
    esp: &File,
    efi: &File,
    root: &Path,
    uid: u32,
    slot: &str,
    backup: &str,
    binding: Identity,
) -> io::Result<PathBuf> {
    let efi_path = snapshot::fd_path(efi);
    match fs::symlink_metadata(efi_path.join("CLOVER")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::other(
                "EFI/CLOVER already exists and will not be overwritten.",
            ));
        }
    }
    let loader = release::verified_private_loader(&root.join(slot), uid)?;
    snapshot::esp_verify(mount, &root.join(backup), uid)?;
    if identity(mount, esp)? != binding || identity(mount, &snapshot::esp_root(mount)?)? != binding
    {
        return Err(invalid());
    }
    let note = tempfile::Builder::new()
        .prefix(".clover-install-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let id = note
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix('.'))
        .ok_or_else(invalid)?
        .to_owned();
    let record = Receipt {
        id,
        identity: binding,
        release: slot.into(),
        backup: backup.into(),
    };
    file(
        note.path(),
        RECEIPT,
        &serde_json::to_vec(&record).map_err(io::Error::other)?,
    )?;
    snapshot::open_dir(note.path())?.sync_all()?;
    // Publish recovery information before materializing the new tree so an
    // interruption after activation never loses the exact rollback identity.
    let note = snapshot::publish(note, root)?;
    let work = tempfile::Builder::new()
        .prefix(".toolbox-clover-build-")
        .tempdir_in(&efi_path)?;
    for (name, bytes) in [
        (LOADER, loader.as_slice()),
        (CONFIG, release::VM_CONFIG),
        (MARKER, record.id.as_bytes()),
    ] {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(work.path().join(name))?;
        out.write_all(bytes)?;
        out.sync_all()?;
    }
    check_tree(&snapshot::open_dir(work.path())?, &record.id)?;
    snapshot::open_dir(work.path())?.sync_all()?;
    if identity(mount, &snapshot::esp_root(mount)?)? != record.identity || !same_efi(mount, efi)? {
        return Err(invalid());
    }
    crate::safe_fs::rename_new(work.path(), &efi_path.join("CLOVER"))?;
    efi.sync_all().map_err(|e| {
        io::Error::other(format!(
            "Clover was placed, but sync failed: {e}. Recovery record: {}",
            note.display()
        ))
    })?;
    Ok(note)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreReceipt {
    id: String,
    identity: Identity,
    stable: firmware::StableEsp,
    inode: u64,
    manifest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outside_sha512: Option<String>,
}

/// File-level restore into an absent Clover directory. The private rehearsal is
/// complete and verified before the volume is touched; the final rename never
/// replaces an existing directory even if one appears after the checks.
#[cfg(test)]
fn restore_missing(
    efi: &File,
    root: &Path,
    uid: u32,
    backup: &str,
    baseline: &str,
    binding: Identity,
) -> io::Result<PathBuf> {
    restore_missing_inner(efi, root, uid, backup, baseline, binding, false, || Ok(()))
}

fn restore_missing_inner(
    efi: &File,
    root: &Path,
    uid: u32,
    backup: &str,
    baseline: &str,
    binding: Identity,
    vendor: bool,
    check_boot: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    check_boot()?;
    let efi_path = snapshot::fd_path(efi);
    let dest = efi_path.join("CLOVER");
    match fs::symlink_metadata(&dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::other(
                "EFI/CLOVER already exists and will not be overwritten.",
            ));
        }
    }
    let private_copy = tempfile::Builder::new()
        .prefix(".clover-restore-input-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let payload = private_copy.path().join("CLOVER");
    fs::create_dir(&payload)?;
    let source = root.join(backup);
    let pinned = vendor.then_some(super::vendor_tree::CANDIDATE_DIGEST);
    let stage = |dest: &Path| {
        if vendor {
            snapshot::stage_pinned_clover(&source, dest, uid, pinned)
        } else {
            snapshot::stage_clover(&source, dest, uid)
        }
    };
    let manifest = stage(&payload)?;
    let loader = snapshot::bounded(&snapshot::open_dir(&payload)?, LOADER.as_ref(), LOADER_CAP)?;
    if !(release::official_loader(&loader) || !vendor && release::previous_official_loader(&loader))
    {
        return Err(io::Error::other(
            "The backup loader is not an exact supported official Clover x86-64 binary.",
        ));
    }

    let mounted_esp = snapshot::esp_root(&binding.mount)?;
    let stable = firmware::stable_esp(&mounted_esp)?;
    snapshot::esp_verify(&binding.mount, &root.join(baseline), uid)?;
    let check_mount = || -> io::Result<()> {
        let mounted = snapshot::esp_root(&binding.mount)?;
        if identity(&binding.mount, &mounted)? == binding
            && firmware::stable_esp(&mounted)? == stable
            && same_efi(&binding.mount, efi)?
        {
            Ok(())
        } else {
            Err(invalid())
        }
    };
    check_mount()?;
    let outside_sha512 = if vendor {
        Some(snapshot::esp_outside_digest(&mounted_esp, &[])?)
    } else {
        None
    };
    snapshot::esp_verify(&binding.mount, &root.join(baseline), uid)?;
    let work = tempfile::Builder::new()
        .prefix(".toolbox-clover-restore-")
        .tempdir_in(&efi_path)?;
    // Revalidate the entire private backup while copying and verify the result.
    // Ensure its loader is still exactly the one already approved above.
    if stage(work.path())? != manifest {
        return Err(invalid());
    }
    let staged = snapshot::open_dir(work.path())?;
    if snapshot::bounded(&staged, LOADER.as_ref(), LOADER_CAP)? != loader {
        return Err(invalid());
    }
    let note = tempfile::Builder::new()
        .prefix(if vendor {
            ".clover-vinstall-"
        } else {
            ".clover-restore-"
        })
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let id = note
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix('.'))
        .ok_or_else(invalid)?
        .to_owned();
    let record = RestoreReceipt {
        id,
        identity: identity(&binding.mount, &mounted_esp)?,
        stable: firmware::stable_esp(&mounted_esp)?,
        inode: staged.metadata()?.ino(),
        manifest,
        outside_sha512,
    };
    file(
        note.path(),
        RESTORE_RECEIPT,
        &serde_json::to_vec(&record).map_err(io::Error::other)?,
    )?;
    snapshot::open_dir(note.path())?.sync_all()?;
    let note = snapshot::publish(note, root)?;
    check_mount()?;
    check_boot()?;
    if let Some(expected) = record.outside_sha512.as_ref() {
        let stage_path = format!(
            "EFI/{}",
            work.path()
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(invalid)?
        );
        if snapshot::esp_outside_digest(&mounted_esp, &[&stage_path])? != *expected {
            return Err(invalid());
        }
    }
    crate::safe_fs::rename_new(work.path(), &dest)?;
    efi.sync_all().map_err(|error| io::Error::other(format!(
        "Clover directory was restored but sync failed: {error}. Recovery record: {}. Do not reboot until the volume is checked.",
        note.display()
    )))?;
    Ok(note)
}

/// Move exactly our restored tree out of the active path. Keeping the entire tree on
/// the same filesystem permits a single no-replace rename and avoids deleting files.
#[cfg(test)]
fn park_restored(efi: &File, note_path: &Path, uid: u32, now: Identity) -> io::Result<PathBuf> {
    park_restored_inner(efi, note_path, uid, now, false, || Ok(()))
}

fn park_restored_inner(
    efi: &File,
    note_path: &Path,
    uid: u32,
    now: Identity,
    vendor: bool,
    check_boot: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    check_boot()?;
    private(note_path, uid, 0o077)?;
    let note = snapshot::open_dir(note_path)?;
    let data = snapshot::bounded(&note, RESTORE_RECEIPT.as_ref(), 4096)?;
    let record: RestoreReceipt = serde_json::from_slice(&data).map_err(io::Error::other)?;
    let prefix = if vendor {
        VENDOR_INSTALL_PREFIX
    } else {
        RESTORE_PREFIX
    };
    let id = local_id(&record.id, prefix).map_err(io::Error::other)?;
    if record.outside_sha512.is_some() != vendor {
        return Err(invalid());
    }
    let same_mount = record.identity == now;
    // Only the pinned full-vendor transaction records both a stable volume
    // identity and its full outside-tree digest. A personal backup restore
    // must continue to use its original mount and boot.
    if note_path.file_name().and_then(|name| name.to_str()) != Some(&id) || !same_mount && !vendor {
        return Err(invalid());
    }
    let check_mount = || -> io::Result<()> {
        let esp = snapshot::esp_root(&now.mount)?;
        if identity(&now.mount, &esp)? != now
            || firmware::stable_esp(&esp)? != record.stable
            || !same_efi(&now.mount, efi)?
        {
            return Err(invalid());
        }
        Ok(())
    };
    check_mount()?;
    let current = snapshot::named_dir(efi, "CLOVER")?;
    let current_metadata = current.metadata()?;
    if same_mount && current_metadata.ino() != record.inode {
        return Err(invalid());
    }
    // A FAT inode from a prior mount/boot is not a durable identity. Verify
    // the exact installed bytes plus the upstream pin, and pin the inode
    // observed on this mount for the in-flight readback.
    let same_tree = |dir: &File| -> io::Result<()> {
        let metadata = dir.metadata()?;
        if metadata.ino() != current_metadata.ino()
            || metadata.dev() != current_metadata.dev()
            || snapshot::clover_digest(dir)? != record.manifest
            || !same_mount && snapshot::vendor_digest(dir)? != super::vendor_tree::CANDIDATE_DIGEST
        {
            return Err(invalid());
        }
        Ok(())
    };
    same_tree(&current)?;
    let base = snapshot::fd_path(efi);
    let active = base.join("CLOVER");
    let parked_name = format!(".{id}-parked");
    let parked = base.join(&parked_name);
    check_mount()?;
    check_boot()?;
    if let Some(expected) = record.outside_sha512.as_ref() {
        let esp = snapshot::esp_root(&now.mount)?;
        if snapshot::esp_outside_digest(&esp, &["EFI/CLOVER"])? != *expected {
            return Err(invalid());
        }
    }
    crate::safe_fs::rename_new(&active, &parked)?;
    if let Err(error) = snapshot::open_dir(&parked).and_then(|dir| same_tree(&dir)) {
        if let Err(rollback) =
            crate::safe_fs::rename_new(&parked, &active).and_then(|()| efi.sync_all())
        {
            return Err(io::Error::other(format!(
                "Clover changed during the move: {error}. Automatic return failed: {rollback}. Check the active path and EFI/{parked_name}; do not reboot."
            )));
        }
        return Err(error);
    }
    efi.sync_all().map_err(|error| io::Error::other(format!(
        "Clover was moved to EFI/{parked_name}, but sync failed: {error}. Do not reboot until checked."
    )))?;
    Ok(now.mount.join("EFI").join(parked_name))
}

fn same_efi(mount: &Path, pinned: &File) -> io::Result<bool> {
    let esp = snapshot::esp_root(mount)?;
    let now = snapshot::named_dir(&esp, "EFI")?.metadata()?;
    let prior = pinned.metadata()?;
    Ok((now.dev(), now.ino()) == (prior.dev(), prior.ino()))
}

fn check_tree(tree: &File, id: &str) -> io::Result<()> {
    let mut names = fs::read_dir(snapshot::fd_path(tree))?
        .map(|r| r.map(|e| e.file_name()))
        .take(4)
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    if names != [LOADER, CONFIG, MARKER] {
        return Err(invalid());
    }
    let bytes = snapshot::bounded(tree, std::ffi::OsStr::new(LOADER), release::LOADER_LEN)?;
    if !release::official_loader(&bytes)
        || snapshot::bounded(tree, std::ffi::OsStr::new(CONFIG), 1024)? != release::VM_CONFIG
        || snapshot::bounded(tree, std::ffi::OsStr::new(MARKER), 64)? != id.as_bytes()
    {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoaderReceipt {
    id: String,
    identity: Identity,
    #[serde(default)]
    durable: Option<DurableLoader>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DurableLoader {
    esp: firmware::StableEsp,
    updated_tree: String,
}

fn current_clover(efi: &File, binding: &Identity) -> io::Result<File> {
    if identity(&binding.mount, &snapshot::esp_root(&binding.mount)?)? != *binding
        || !same_efi(&binding.mount, efi)?
    {
        return Err(invalid());
    }
    snapshot::named_dir(efi, "CLOVER")
}

fn update_loader(
    esp: &File,
    efi: &File,
    root: &Path,
    uid: u32,
    release_id: &str,
    backup: &str,
    binding: Identity,
) -> io::Result<PathBuf> {
    let next = release::verified_private_loader(&root.join(release_id), uid)?;
    let clover = current_clover(efi, &binding)?;
    let old = snapshot::bounded(&clover, LOADER.as_ref(), LOADER_CAP)?;
    if !release::previous_official_loader(&old) {
        return Err(io::Error::other(
            "Current loader is not the exact official Clover 5175 x86-64 release; nothing was overwritten.",
        ));
    }
    snapshot::esp_verify(&binding.mount, &root.join(backup), uid)?;
    if identity(&binding.mount, esp)? != binding {
        return Err(invalid());
    }
    let draft = tempfile::Builder::new()
        .prefix(".clover-loader-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let id = draft
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix('.'))
        .ok_or_else(invalid)?
        .to_owned();
    let mut before = None;
    let durable = firmware::stable_esp(esp)
        .ok()
        .map(|stable| {
            let original_tree = snapshot::esp_digest(esp, None)?;
            let updated_tree = snapshot::esp_digest(esp, Some((&old, &next)))?;
            // Corroborate the live tree and the same backup immediately again.
            snapshot::esp_verify(&binding.mount, &root.join(backup), uid)?;
            if snapshot::esp_digest(esp, None)? != original_tree {
                return Err(invalid());
            }
            before = Some(original_tree);
            Ok::<_, io::Error>(DurableLoader {
                esp: stable,
                updated_tree,
            })
        })
        .transpose()?;
    let record = LoaderReceipt {
        id,
        identity: binding,
        durable,
    };
    file(draft.path(), PREVIOUS, &old)?;
    file(draft.path(), CURRENT, &next)?;
    file(
        draft.path(),
        LOADER_RECEIPT,
        &serde_json::to_vec(&record).map_err(io::Error::other)?,
    )?;
    snapshot::open_dir(draft.path())?.sync_all()?;
    let note = snapshot::publish(draft, root)?;
    let live = current_clover(efi, &record.identity)?;
    let a = clover.metadata()?;
    let b = live.metadata()?;
    if (a.dev(), a.ino()) != (b.dev(), b.ino())
        || before.is_some_and(|old| snapshot::esp_digest(esp, None).as_ref().ok() != Some(&old))
    {
        return Err(invalid());
    }
    live::install(&live, LOADER, &old, &next).map_err(|error| {
        io::Error::other(format!("{error} Recovery record: {}", note.display()))
    })?;
    Ok(note)
}

fn undo_loader(efi: &File, note: &Path, uid: u32, binding: Identity) -> io::Result<PathBuf> {
    private(note, uid, 0o077)?;
    let handle = snapshot::open_dir(note)?;
    let record: LoaderReceipt =
        serde_json::from_slice(&snapshot::bounded(&handle, LOADER_RECEIPT.as_ref(), 4096)?)
            .map_err(io::Error::other)?;
    local_id(&record.id, "clover-loader-").map_err(io::Error::other)?;
    if note.file_name() != Some(record.id.as_ref()) {
        return Err(invalid());
    }
    if record.identity != binding {
        let Some(durable) = record.durable else {
            return Err(io::Error::other(
                "No stable GPT/FAT evidence was recorded; use only the original boot and mount.",
            ));
        };
        let mounted = snapshot::esp_root(&binding.mount)?;
        if identity(&binding.mount, &mounted)? != binding
            || firmware::stable_esp(&mounted)? != durable.esp
            || snapshot::esp_digest(&mounted, None)? != durable.updated_tree
        {
            return Err(io::Error::other(
                "The GPT ESP, FAT volume, or expected post-update file tree does not match; nothing was overwritten.",
            ));
        }
    }
    let previous = snapshot::bounded(&handle, PREVIOUS.as_ref(), LOADER_CAP)?;
    let current = snapshot::bounded(&handle, CURRENT.as_ref(), LOADER_CAP)?;
    if !release::previous_official_loader(&previous) || !release::official_loader(&current) {
        return Err(invalid());
    }
    live::install(&current_clover(efi, &binding)?, LOADER, &current, &previous)?;
    Ok(note.to_owned())
}

fn undo(efi: &File, note: &Path, uid: u32, current: Identity) -> io::Result<PathBuf> {
    private(note, uid, 0o077)?;
    let handle = snapshot::open_dir(note)?;
    let b = snapshot::bounded(&handle, std::ffi::OsStr::new(RECEIPT), 4096)?;
    let record: Receipt = serde_json::from_slice(&b).map_err(io::Error::other)?;
    if record.identity != current || note.file_name() != Some(std::ffi::OsStr::new(&record.id)) {
        return Err(invalid());
    }
    local_id(&record.id, "clover-install-").map_err(io::Error::other)?;
    if !same_efi(&current.mount, efi)? {
        return Err(invalid());
    }
    let base = snapshot::fd_path(efi);
    let src = snapshot::named_dir(efi, "CLOVER")?;
    check_tree(&src, &record.id)?;
    let candidate = base.join(format!(".{}-rollback", record.id));
    crate::safe_fs::rename_new(&base.join("CLOVER"), &candidate)?;
    let parked = snapshot::open_dir(&candidate)?;
    if check_tree(&parked, &record.id).is_err() {
        crate::safe_fs::rename_new(&candidate, &base.join("CLOVER"))?;
        return Err(invalid());
    }
    let path = snapshot::fd_path(&parked);
    for name in [LOADER, CONFIG, MARKER] {
        fs::remove_file(path.join(name)).map_err(|e| {
            io::Error::other(format!(
                "Clover was disabled, but cleanup of its parked files failed: {e}"
            ))
        })?;
    }
    parked.sync_all()?;
    fs::remove_dir(candidate)?;
    efi.sync_all()?;
    Ok(note.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_initial_install_accepts_only_standard_mounts_and_distinct_receipts() {
        let install = "clover-vendor-install-new";
        let park = "clover-vendor-install-park";
        let op = Operation::parse(install, "/esp|clover-vendor-abc123|esp-files-xyz123").unwrap();
        assert!(matches!(op, Operation::RestoreMissing { vendor: true, .. }));
        assert!(op.describe(true).contains("secondary ESP"));
        assert!(
            Operation::parse(install, "/tmp/esp|clover-vendor-abc123|esp-files-xyz123").is_err()
        );
        assert!(Operation::parse(install, "/esp|clover-abc123|esp-files-xyz123").is_err());
        assert!(Operation::parse(park, "/esp|clover-restore-abc123").is_err());
        assert!(Operation::parse("clover-restore-park", "/esp|clover-vinstall-abc123").is_err());
        assert!(Operation::parse(park, "/esp|clover-vinstall-abc123").is_ok());
    }
    #[test]
    fn secure_boot_gate_needs_an_explicit_currently_disabled_value() {
        assert!(disabled_flag(&[7, 0, 0, 0, 0]));
        assert!(!disabled_flag(&[7, 0, 0, 0, 1]));
        assert!(!disabled_flag(&[0, 0, 0, 0, 0]));
        assert!(!disabled_flag(&[7, 0, 0, 0]));
        assert!(!disabled_flag(&[7, 0, 0, 0, 0, 0]));
        assert!(
            Operation::parse(
                "clover-install-new",
                "/tmp/efi|clover-release-abcdef|esp-files-abcdef"
            )
            .is_err()
        );
        assert!(
            Operation::parse("clover-install-rollback", "/esp|clover-install-../../etc").is_err()
        );
    }

    #[test]
    #[ignore = "uses a disposable CI VFAT loop image and genuine official archive"]
    fn real_vfat_first_install_and_exact_rollback() {
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        let home = PathBuf::from(std::env::var_os("TOOLBOX_TEST_CLOVER_HOME").unwrap());
        let archive = PathBuf::from(std::env::var_os("TOOLBOX_TEST_CLOVER_ZIP").unwrap());
        assert!(home.starts_with(PathBuf::from(std::env::var_os("RUNNER_TEMP").unwrap())));
        let uid = unsafe { libc::geteuid() };
        assert_ne!(uid, 0);
        let phase = std::env::var("TOOLBOX_TEST_CLOVER_PHASE");
        if matches!(phase.as_deref(), Ok("new-mount" | "wrong-fat")) {
            let mount = Path::new("/efi");
            let esp = snapshot::esp_root(mount).unwrap();
            let efi = snapshot::named_dir(&esp, "EFI").unwrap();
            let root = drafts(&home, uid).unwrap();
            let id = fs::read_to_string(home.join("remount-test-receipt")).unwrap();
            let current = || identity(mount, &esp).unwrap();
            if phase.as_deref() == Ok("wrong-fat") {
                assert!(undo_loader(&efi, &root.join(&id), uid, current()).is_err());
                super::super::firmware::checked_loader(&esp).unwrap();
                return;
            }
            let config = mount.join("EFI/CLOVER/config.plist");
            let config_before = fs::read(&config).unwrap();
            fs::write(&config, b"changed since update").unwrap();
            assert!(undo_loader(&efi, &root.join(&id), uid, current()).is_err());
            super::super::firmware::checked_loader(&esp).unwrap();
            fs::write(&config, config_before).unwrap();
            undo_loader(&efi, &root.join(&id), uid, current()).unwrap();
            let older = fs::read(mount.join("EFI/CLOVER").join(LOADER)).unwrap();
            assert!(release::previous_official_loader(&older));
            eprintln!(
                "Clover verified loader rollback passed through a different VFAT mount; the changed ESP tree was refused."
            );

            let vendor_zip =
                PathBuf::from(std::env::var_os("TOOLBOX_TEST_CLOVER_FULL_ZIP").unwrap());
            let candidate =
                super::super::vendor_tree::stage(&vendor_zip, &home, uid, true, None).unwrap();
            let candidate_id = candidate.file_name().unwrap().to_str().unwrap();
            let baseline = snapshot::esp_backup(mount, &home, uid).unwrap();
            let baseline_id = baseline.file_name().unwrap().to_str().unwrap();
            let note = replace::replace(
                &esp,
                &efi,
                &root,
                uid,
                candidate_id,
                baseline_id,
                current(),
                || Ok(()),
            )
            .unwrap();
            let separate_mount = Path::new("/esp");
            let other_esp = snapshot::esp_root(separate_mount).unwrap();
            let other_efi = snapshot::named_dir(&other_esp, "EFI").unwrap();
            let now = || identity(separate_mount, &other_esp).unwrap();
            assert_ne!(current().mount_id, now().mount_id);
            assert!(replace::rollback(&other_efi, &note, uid, now()).is_err());

            let other_loader = separate_mount.join("EFI/SteamOS/steam.efi");
            let bytes = fs::read(&other_loader).unwrap();
            fs::write(&other_loader, b"external bootloader change").unwrap();
            let recover = || replace::recover(&other_esp, &other_efi, &note, uid, now(), || Ok(()));
            assert!(recover().is_err());
            super::super::firmware::checked_loader(&other_esp).unwrap();
            fs::write(&other_loader, bytes).unwrap();

            let receipt_path = note.join("clover-tree-v1.json");
            let receipt = fs::read(&receipt_path).unwrap();
            let mut legacy: serde_json::Value = serde_json::from_slice(&receipt).unwrap();
            legacy.as_object_mut().unwrap().remove("outside_sha512");
            fs::write(&receipt_path, serde_json::to_vec(&legacy).unwrap()).unwrap();
            assert!(recover().is_err());
            fs::write(&receipt_path, &receipt).unwrap();
            let mut wrong_id: serde_json::Value = serde_json::from_slice(&receipt).unwrap();
            wrong_id["stable"]["fat_volume"] = serde_json::json!("5555-BB01");
            fs::write(&receipt_path, serde_json::to_vec(&wrong_id).unwrap()).unwrap();
            assert!(recover().is_err());
            fs::write(&receipt_path, &receipt).unwrap();
            assert!(
                replace::recover(&other_esp, &other_efi, &note, uid, now(), || Err(invalid()))
                    .is_err()
            );
            let active = separate_mount.join("EFI/CLOVER");
            let id = note.file_name().unwrap().to_str().unwrap();
            let held = separate_mount
                .join("EFI")
                .join(format!(".{id}-replacement"));
            // The old tree must not be activated if there is no proven replacement copy.
            fs::rename(&active, separate_mount.join("EFI/arbitrary-name")).unwrap();
            assert!(recover().is_err());
            assert!(!active.exists());
            fs::rename(separate_mount.join("EFI/arbitrary-name"), &held).unwrap();
            recover().unwrap();
            assert_eq!(fs::read(active.join(LOADER)).unwrap(), older);
            assert!(held.join("drivers/UEFI/FSInject.efi").is_file());
            assert!(recover().is_err());
            fs::remove_dir_all(held).unwrap(); // fixture only
            snapshot::esp_verify(separate_mount, &baseline, uid).unwrap();
            eprintln!(
                "Recovered the exact official Clover replacement across two VFAT mounts; changed unrelated files, stale IDs, old receipts and missing evidence were refused."
            );
            // Fresh install under /efi, then explicitly park it through the
            // other mount. No manufacturing of a successful mount identity.
            let fixture_saved = mount.join("EFI/CLOVER-cross-mount-test");
            fs::rename(mount.join("EFI/CLOVER"), &fixture_saved).unwrap();
            let blank = snapshot::esp_backup(mount, &home, uid).unwrap();
            let fresh = restore_missing_inner(
                &efi,
                &root,
                uid,
                candidate_id,
                blank.file_name().unwrap().to_str().unwrap(),
                current(),
                true,
                || Ok(()),
            )
            .unwrap();
            let receipt_path = fresh.join(RESTORE_RECEIPT);
            let original = fs::read(&receipt_path).unwrap();
            let mut altered: RestoreReceipt = serde_json::from_slice(&original).unwrap();
            let park = || park_restored_inner(&other_efi, &fresh, uid, now(), true, || Ok(()));
            let stable_loader = fs::read(&other_loader).unwrap();
            altered.stable.partition = "88888888-8888-4888-8888-888888888888".to_owned();
            fs::write(&receipt_path, serde_json::to_vec(&altered).unwrap()).unwrap();
            assert!(park().is_err());
            fs::write(&receipt_path, &original).unwrap();
            fs::write(&other_loader, b"foreign change after install").unwrap();
            assert!(park().is_err());
            fs::write(&other_loader, &stable_loader).unwrap();
            let driver = active.join("drivers/UEFI/FSInject.efi");
            let official = fs::read(&driver).unwrap();
            fs::write(&driver, b"foreign driver plus matching receipt").unwrap();
            let mut altered: RestoreReceipt = serde_json::from_slice(&original).unwrap();
            altered.manifest =
                snapshot::clover_digest(&snapshot::open_dir(&active).unwrap()).unwrap();
            fs::write(&receipt_path, serde_json::to_vec(&altered).unwrap()).unwrap();
            assert!(park().is_err());
            assert_eq!(
                fs::read(&driver).unwrap(),
                b"foreign driver plus matching receipt"
            );
            fs::write(&receipt_path, original).unwrap();
            fs::write(&driver, &official).unwrap();
            let gate = std::cell::Cell::new(0);
            assert!(
                park_restored_inner(&other_efi, &fresh, uid, now(), true, || {
                    gate.set(gate.get() + 1);
                    if gate.get() == 1 {
                        Ok(())
                    } else {
                        Err(invalid())
                    }
                })
                .is_err()
            );
            assert_eq!(gate.get(), 2);
            let parked = park().unwrap();
            assert!(!active.exists());
            assert_eq!(
                fs::read(parked.join("drivers/UEFI/FSInject.efi")).unwrap(),
                official
            );
            assert_eq!(fs::read(&other_loader).unwrap(), stable_loader);
            assert!(park().is_err());
            fs::remove_dir_all(parked).unwrap(); // disposable test only
            snapshot::esp_verify(separate_mount, &blank, uid).unwrap();
            fs::rename(fixture_saved, mount.join("EFI/CLOVER")).unwrap();
            eprintln!(
                "Parked the pinned fresh Clover install across two VFAT mounts; wrong GPT, foreign files, forged manifest, and a changed boot guard were refused."
            );
            return;
        }
        let mount = Path::new("/esp");
        let esp = snapshot::esp_root(mount).unwrap();
        let efi = snapshot::named_dir(&esp, "EFI").unwrap();
        assert_eq!(
            fs::read(mount.join("EFI/SteamOS/steam.efi")).unwrap(),
            b"disposable first-install fixture\n"
        );
        assert!(!mount.join("EFI/BOOT").exists());
        let data = drafts(&home, uid).unwrap();
        let release_path = release::Release::Stage(archive).run(&home, uid).unwrap();
        let release_id = release_path.file_name().unwrap().to_str().unwrap();
        let backup = snapshot::esp_backup(mount, &home, uid).unwrap();
        let backup_id = backup.file_name().unwrap().to_str().unwrap();
        let current = || identity(mount, &esp).unwrap();
        let run = || {
            install(
                mount,
                &esp,
                &efi,
                &data,
                uid,
                release_id,
                backup_id,
                current(),
            )
        };
        fs::write(mount.join("unexpected"), b"changed baseline").unwrap();
        assert!(run().is_err());
        fs::remove_file(mount.join("unexpected")).unwrap();
        let receipt = run().unwrap();
        assert!(run().is_err());
        let installed = mount.join("EFI/CLOVER");
        assert!(installed.join(LOADER).is_file());
        super::super::firmware::checked_loader(&esp).unwrap();
        let loader_path = installed.join(LOADER);
        let official = fs::read(&loader_path).unwrap();
        let mut changed = official.clone();
        let last = changed.last_mut().unwrap();
        *last ^= 1;
        fs::write(&loader_path, changed).unwrap();
        assert!(super::super::firmware::checked_loader(&esp).is_err());
        fs::write(&loader_path, official).unwrap();
        assert!(!mount.join("EFI/BOOT").exists());
        fs::write(installed.join(CONFIG), b"unrelated edit").unwrap();
        assert!(undo(&efi, &receipt, uid, current()).is_err());
        assert_eq!(fs::read(installed.join(CONFIG)).unwrap(), b"unrelated edit");
        fs::write(installed.join(CONFIG), release::VM_CONFIG).unwrap();
        undo(&efi, &receipt, uid, current()).unwrap();
        assert!(!installed.exists());
        snapshot::esp_verify(mount, &backup, uid).unwrap();

        // Our active tool entry point adds the real Secure Boot guard. The
        // transaction below runs only on the private fixture, not host efivars.
        let older = fs::read(std::env::var_os("TOOLBOX_TEST_CLOVER_5175").unwrap()).unwrap();
        assert!(release::previous_official_loader(&older));
        fs::create_dir(&installed).unwrap();
        fs::write(&loader_path, &older).unwrap();
        fs::write(installed.join(CONFIG), b"isolated fixture config").unwrap();
        fs::create_dir(installed.join("drivers")).unwrap();
        fs::write(installed.join("drivers/ignored.efi"), b"fixture driver").unwrap();
        let old_backup = snapshot::esp_backup(mount, &home, uid).unwrap();
        let old_id = old_backup.file_name().unwrap().to_str().unwrap();
        let attempt = || update_loader(&esp, &efi, &data, uid, release_id, old_id, current());
        fs::write(installed.join(CONFIG), b"unexpected change").unwrap();
        assert!(attempt().is_err());
        assert_eq!(fs::read(&loader_path).unwrap(), older);
        fs::write(installed.join(CONFIG), b"isolated fixture config").unwrap();
        let note = attempt().unwrap();
        assert!(attempt().is_err());
        let latest = fs::read(&loader_path).unwrap();
        assert!(release::official_loader(&latest));
        fs::write(&loader_path, b"foreign update after transaction").unwrap();
        assert!(undo_loader(&efi, &note, uid, current()).is_err());
        assert_eq!(
            fs::read(&loader_path).unwrap(),
            b"foreign update after transaction"
        );
        fs::write(&loader_path, &latest).unwrap();
        undo_loader(&efi, &note, uid, current()).unwrap();
        assert_eq!(fs::read(&loader_path).unwrap(), older);
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();

        // Restore a complete file-level backup into a genuinely missing EFI/CLOVER.
        let save = snapshot::backup(mount, &home, uid).unwrap();
        let save_id = save.file_name().unwrap().to_str().unwrap();
        let restored = || restore_missing(&efi, &data, uid, save_id, backup_id, current());
        assert!(restored().is_err()); // Never overwrite a present directory.
        fs::remove_dir_all(&installed).unwrap(); // Disposable isolated image.
        fs::write(mount.join("unexpected"), b"changed current volume").unwrap();
        assert!(restored().is_err());
        assert!(!installed.exists());
        fs::remove_file(mount.join("unexpected")).unwrap();
        let driver = save.join("CLOVER/drivers/ignored.efi");
        fs::write(&driver, b"tampered snapshot").unwrap();
        assert!(restored().is_err());
        assert!(!installed.exists());
        fs::write(&driver, b"fixture driver").unwrap();
        let restoration = restored().unwrap();
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        assert!(restored().is_err());
        let mut other_mount = current();
        other_mount.mount_id += 1;
        assert!(park_restored(&efi, &restoration, uid, other_mount).is_err());
        let driver_live = installed.join("drivers/ignored.efi");
        fs::write(&driver_live, b"edited after restore").unwrap();
        assert!(park_restored(&efi, &restoration, uid, current()).is_err());
        assert_eq!(fs::read(&driver_live).unwrap(), b"edited after restore");
        fs::write(&driver_live, b"fixture driver").unwrap();
        let parking = mount.join("EFI").join(format!(
            ".{}-parked",
            restoration.file_name().unwrap().to_str().unwrap()
        ));
        fs::create_dir(&parking).unwrap();
        assert!(park_restored(&efi, &restoration, uid, current()).is_err());
        assert!(installed.is_dir() && parking.is_dir());
        fs::remove_dir(&parking).unwrap();
        assert_eq!(
            park_restored(&efi, &restoration, uid, current()).unwrap(),
            parking
        );
        assert!(!installed.exists());
        assert_eq!(
            fs::read(parking.join("drivers/ignored.efi")).unwrap(),
            b"fixture driver"
        );
        assert_eq!(fs::read(parking.join(LOADER)).unwrap(), older);
        assert!(park_restored(&efi, &restoration, uid, current()).is_err());
        assert_eq!(
            fs::read(save.join("CLOVER/drivers/ignored.efi")).unwrap(),
            b"fixture driver"
        );
        eprintln!(
            "Parked the exact restored Clover directory on VFAT; changed files, different mount, and existing parking path were refused."
        );
        // Reset the disposable fixture for the separate cross-mount loader case.
        fs::rename(&parking, &installed).unwrap();
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        eprintln!(
            "Restored the entire missing Clover directory on real VFAT; existing directory, changed ESP, and tampered backup were refused."
        );
        eprintln!(
            "Official Clover 5175 to 5176 single-loader replacement and exact rollback passed on VFAT; other files unchanged."
        );
        fs::write(installed.join(CONFIG), b"replacement snapshot").unwrap();
        fs::write(installed.join("drivers/added.efi"), b"second driver").unwrap();
        let replacement = snapshot::backup(mount, &home, uid).unwrap();
        let replacement_id = replacement.file_name().unwrap().to_str().unwrap();
        fs::remove_file(installed.join("drivers/added.efi")).unwrap();
        fs::write(installed.join(CONFIG), b"isolated fixture config").unwrap();
        let apply = |baseline: &str| {
            replace::replace(
                &esp,
                &efi,
                &data,
                uid,
                replacement_id,
                baseline,
                current(),
                || Ok(()),
            )
        };
        assert!(apply(backup_id).is_err()); // Current tree no longer matches baseline.
        let tree = apply(old_id).unwrap();
        let id = tree.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            fs::read(installed.join("drivers/added.efi")).unwrap(),
            b"second driver"
        );
        assert_eq!(
            fs::read(installed.join(CONFIG)).unwrap(),
            b"replacement snapshot"
        );
        fs::write(installed.join(CONFIG), b"unexpected subsequent edit").unwrap();
        assert!(replace::rollback(&efi, &tree, uid, current()).is_err());
        fs::write(installed.join(CONFIG), b"replacement snapshot").unwrap();
        replace::rollback(&efi, &tree, uid, current()).unwrap();
        let held = mount.join("EFI").join(format!(".{id}-replacement"));
        assert!(held.join("drivers/added.efi").is_file());
        assert!(!installed.join("drivers/added.efi").exists());
        fs::remove_dir_all(&held).unwrap(); // disposable fixture only
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        let interrupted = apply(old_id).unwrap();
        let interrupt_id = interrupted.file_name().unwrap().to_str().unwrap();
        let held = mount
            .join("EFI")
            .join(format!(".{interrupt_id}-replacement"));
        fs::rename(&installed, &held).unwrap(); // Simulate interruption during recovery after moving new.
        replace::rollback(&efi, &interrupted, uid, current()).unwrap();
        assert!(held.join("drivers/added.efi").is_file());
        fs::remove_dir_all(&held).unwrap(); // disposable fixture only
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        eprintln!(
            "Replaced the whole Clover directory on a disposable VFAT image and verified exact rollback, including recovery after interruption."
        );

        let vendor_zip = PathBuf::from(std::env::var_os("TOOLBOX_TEST_CLOVER_FULL_ZIP").unwrap());
        let candidate =
            super::super::vendor_tree::stage(&vendor_zip, &home, uid, true, None).unwrap();
        let candidate_id = candidate.file_name().unwrap().to_str().unwrap();
        let apply_vendor = || {
            replace::replace(
                &esp,
                &efi,
                &data,
                uid,
                candidate_id,
                old_id,
                current(),
                || Ok(()),
            )
        };
        let driver = candidate.join("CLOVER/drivers/UEFI/FSInject.efi");
        let driver_bytes = fs::read(&driver).unwrap();
        fs::write(&driver, b"impostor driver").unwrap();
        // Recreate a self-consistent receipt around tampered bytes. A mutable
        // receipt is not enough to qualify as the official candidate.
        let bad = snapshot::save_vendor_candidate(
            &snapshot::open_dir(&candidate.join("CLOVER")).unwrap(),
            &data,
        )
        .unwrap();
        assert!(
            replace::replace(
                &esp,
                &efi,
                &data,
                uid,
                bad.file_name().unwrap().to_str().unwrap(),
                old_id,
                current(),
                || Ok(()),
            )
            .is_err()
        );
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        let prefs = super::super::vendor_preferences::Preferences::read(
            br#"<plist version="1.0"><dict><key>Boot</key><dict><key>DefaultVolume</key><string>SteamOS</string><key>Timeout</key><integer>7</integer></dict></dict></plist>"#,
        ).unwrap();
        let menu =
            super::super::vendor_tree::stage(&vendor_zip, &home, uid, true, Some(&prefs)).unwrap();
        let menu_id = menu.file_name().unwrap().to_str().unwrap();
        let apply_menu =
            |id| replace::replace(&esp, &efi, &data, uid, id, old_id, current(), || Ok(()));
        let menu_config = menu.join("CLOVER/config.plist");
        let valid = fs::read_to_string(&menu_config).unwrap();
        assert!(valid.contains("<integer>-1</integer>"));
        fs::write(
            &menu_config,
            valid.replace("<integer>-1</integer>", "<integer>0</integer>"),
        )
        .unwrap();
        let tampered = snapshot::save_vendor_candidate(
            &snapshot::open_dir(&menu.join("CLOVER")).unwrap(),
            &data,
        )
        .unwrap();
        assert!(apply_menu(tampered.file_name().unwrap().to_str().unwrap()).is_err());
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        fs::write(&menu_config, &valid).unwrap();
        let menu_note = apply_menu(menu_id).unwrap();
        assert_eq!(fs::read_to_string(installed.join(CONFIG)).unwrap(), valid);
        replace::rollback(&efi, &menu_note, uid, current()).unwrap();
        let id = menu_note.file_name().unwrap().to_str().unwrap();
        fs::remove_dir_all(mount.join("EFI").join(format!(".{id}-replacement"))).unwrap(); // disposable only
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        eprintln!(
            "Pinned Clover menu migration applied and rolled back on disposable VFAT; an auto-boot edit with a regenerated receipt was rejected."
        );
        fs::write(&driver, driver_bytes).unwrap();
        let note = apply_vendor().unwrap();
        assert_eq!(
            fs::read(installed.join(CONFIG)).unwrap(),
            release::VM_CONFIG
        );
        assert!(installed.join("drivers/UEFI/FSInject.efi").is_file());
        assert!(!installed.join("drivers/ignored.efi").exists());
        assert!(!mount.join("EFI/BOOT").exists());
        super::super::firmware::checked_loader(&esp).unwrap();
        // Export the bytes of the actual replaced fixture, not a second
        // reconstructed application tree. No other writer is present in this
        // private CI mount namespace; rollback starts only after the copy.
        let scratch = home.parent().unwrap();
        let fixture = scratch.join("blank.img");
        assert!(fs::symlink_metadata(&fixture).unwrap().is_file());
        assert_eq!(fs::metadata(&fixture).unwrap().len(), 64 * 1024 * 1024);
        assert_eq!(unsafe { libc::syncfs(esp.as_raw_fd()) }, 0);
        let witness = scratch.join("official-applied.img");
        assert!(!witness.exists());
        assert_eq!(fs::copy(&fixture, &witness).unwrap(), 64 * 1024 * 1024);
        replace::rollback(&efi, &note, uid, current()).unwrap();
        let id = note.file_name().unwrap().to_str().unwrap();
        fs::remove_dir_all(mount.join("EFI").join(format!(".{id}-replacement"))).unwrap();
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();
        eprintln!(
            "Installed the pinned Clover 5176 UEFI candidate in a disposable VFAT image and restored the exact previous EFI tree."
        );

        // Finish the pinned upstream full-tree first install in this same disposable image.
        // The real entry point requires independent firmware evidence through the callback.
        fs::remove_dir_all(&installed).unwrap();
        snapshot::esp_verify(mount, &backup, uid).unwrap();
        let official_install =
            |id| restore_missing_inner(&efi, &data, uid, id, backup_id, current(), true, || Ok(()));
        assert!(official_install(tampered.file_name().unwrap().to_str().unwrap()).is_err());
        assert!(!installed.exists());
        let gate = std::cell::Cell::new(0);
        let refused = restore_missing_inner(
            &efi,
            &data,
            uid,
            menu_id,
            backup_id,
            current(),
            true,
            || {
                gate.set(gate.get() + 1);
                if gate.get() == 1 {
                    Ok(())
                } else {
                    Err(io::Error::other("independent boot changed"))
                }
            },
        );
        assert!(refused.is_err() && gate.get() == 2 && !installed.exists());
        snapshot::esp_verify(mount, &backup, uid).unwrap();
        let fresh = official_install(menu_id).unwrap();
        assert_eq!(fs::read_to_string(installed.join(CONFIG)).unwrap(), valid);
        assert!(installed.join("drivers/UEFI/FSInject.efi").is_file());
        assert!(!mount.join("EFI/BOOT").exists());
        assert!(official_install(menu_id).is_err());
        assert!(park_restored(&efi, &fresh, uid, current()).is_err());
        let outside = mount.join("outside-marker");
        fs::write(&outside, b"foreign volume change").unwrap();
        let park = || park_restored_inner(&efi, &fresh, uid, current(), true, || Ok(()));
        assert!(park().is_err() && installed.exists());
        fs::remove_file(&outside).unwrap();
        let parked = park().unwrap();
        assert!(!installed.exists() && parked.join("drivers/UEFI/FSInject.efi").is_file());
        assert_eq!(fs::read_to_string(parked.join(CONFIG)).unwrap(), valid);
        fs::remove_dir_all(&parked).unwrap(); // disposable test only
        snapshot::esp_verify(mount, &backup, uid).unwrap();
        eprintln!(
            "Pinned full Clover first install on disposable VFAT: false boot guard, forged candidate and changed outside files refused; active tree parked without touching other loaders."
        );
        restore_missing(&efi, &data, uid, save_id, backup_id, current()).unwrap();
        snapshot::esp_verify(mount, &old_backup, uid).unwrap();

        let second = attempt().unwrap();
        fs::write(
            home.join("remount-test-receipt"),
            second.file_name().unwrap().as_encoded_bytes(),
        )
        .unwrap();
    }
}
