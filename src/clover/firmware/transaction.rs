//! Explicit administrator-only update of one existing UEFI variable. No unlink,
//! create, attribute clearing, reboot, entry creation, or change to BootNext.
use super::{GUID, MAX_ORDER, Request, invalid, open_variables, order, plan_first, read};
use crate::clover::{install, snapshot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const STATE: &str = "/var/lib/steamos-toolbox-uefi";
const RECEIPT: &str = "boot-order-v1.json";

#[derive(Clone, Copy, Debug)]
pub enum Operation {
    First(&'static str),
    Rollback,
}

impl Operation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        match args {
            [one, mount] if one == "first" => Ok(Self::First(Request::standard(mount)?)),
            [one] if one == "rollback" => Ok(Self::Rollback),
            _ => Err(
                "Use clover-order first /esp (or another standard mount), or clover-order rollback. No custom firmware variable paths.",
            ),
        }
    }

    pub fn describe(self) -> String {
        match self {
            Self::First(mount) => format!("Move the one verified existing Clover entry for {mount} to the front of BootOrder. Keep all other entries and BootNext. Requires Secure Boot already off, and saves an administrator-only recovery record before writing."),
            Self::Rollback => "Restore the exact previous BootOrder only in the same boot and only if the ordered firmware entries have not changed. No reboot or EFI file changes.".into(),
        }
    }

    pub fn apply(self) -> io::Result<bool> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Only an administrator can apply UEFI changes.",
            ));
        }
        install::secure_boot_off()?;
        let dir = open_variables()?;
        let vars = snapshot::fd_path(&dir);
        let boot = boot_id()?;
        let root = Path::new(STATE);
        let locked = state(root, matches!(self, Self::First(_)))?;
        let path = snapshot::fd_path(&locked).join(RECEIPT);
        match self {
            Self::First(mount) => {
                let plan = plan_first(mount)?;
                if plan.before == plan.after {
                    return Ok(false);
                }
                let evidence = Evidence::read(&vars, &plan.before)?;
                let condition = read_order(&vars)?;
                if condition != encode(&plan.before) || plan != plan_first(mount)? {
                    return Err(changed());
                }
                let receipt = Receipt {
                    boot,
                    clover: plan.clover,
                    before: plan.before,
                    after: plan.after,
                    evidence,
                };
                receipt.validate()?;
                persist(&path, &locked, &receipt)?;
                commit(
                    &vars,
                    &receipt.before,
                    &receipt.after,
                    &receipt,
                    &mut |data| write_uefi(&vars, data),
                )?;
                Ok(true)
            }
            Self::Rollback => {
                let receipt = load(&path)?;
                receipt.validate()?;
                if receipt.boot != boot {
                    return Err(io::Error::other(
                        "Recovery is restricted to the boot which created the receipt. No firmware changes were made.",
                    ));
                }
                let restored = restore(&vars, &receipt, &mut |data| write_uefi(&vars, data))?;
                fs::remove_file(path)?;
                locked.sync_all()?;
                Ok(restored)
            }
        }
    }
}

fn changed() -> io::Error {
    io::Error::other(
        "Firmware order or entry bytes differ from the verified state. No further change attempted; any recovery record was retained.",
    )
}

fn boot_id() -> io::Result<String> {
    let mut text = String::new();
    File::open("/proc/sys/kernel/random/boot_id")?
        .take(65)
        .read_to_string(&mut text)?;
    let id = text.trim();
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err(invalid());
    }
    Ok(id.into())
}

fn state(root: &Path, create: bool) -> io::Result<File> {
    let parent = root.parent().ok_or_else(invalid)?;
    let m = fs::symlink_metadata(parent)?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 || parent.canonicalize()? != parent {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "UEFI recovery requires a real root-owned /var/lib directory that other users cannot write.",
        ));
    }
    if create {
        match fs::DirBuilder::new().mode(0o700).create(root) {
            Ok(()) => File::open(parent)?.sync_all()?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let dir = snapshot::open_dir(root)?;
    let m = dir.metadata()?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o7777 != 0o700 {
        return Err(invalid());
    }
    if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::other(
            "Another Toolbox firmware operation holds the recovery directory.",
        ));
    }
    Ok(dir)
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    current: Option<Vec<u8>>,
    next: Option<Vec<u8>>,
    digests: Vec<[u8; 32]>,
}

impl Evidence {
    fn read(vars: &Path, ids: &[u16]) -> io::Result<Self> {
        let optional = |name: &str| match read(vars, name, 6) {
            Ok(bytes) if bytes.len() == 6 => Ok(Some(bytes)),
            Ok(_) => Err(invalid()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        };
        let current = optional("BootCurrent")?;
        let next = optional("BootNext")?;
        let digests = ids
            .iter()
            .map(|id| {
                read(vars, &format!("Boot{id:04X}"), 64 * 1024)
                    .map(|bytes| Sha256::digest(&bytes).into())
            })
            .collect::<io::Result<Vec<[u8; 32]>>>()?;
        Ok(Self {
            current,
            next,
            digests,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    boot: String,
    clover: u16,
    before: Vec<u16>,
    after: Vec<u16>,
    evidence: Evidence,
}

impl Receipt {
    fn validate(&self) -> io::Result<()> {
        let moved = |id| {
            std::iter::once(id)
                .chain(self.before.iter().copied().filter(move |x| *x != id))
                .collect::<Vec<u16>>()
        };
        if order(&encode(&self.before))? != self.before
            || self.evidence.digests.len() != self.before.len()
            || !self.before.contains(&self.clover)
            || self.before == self.after
            || self.after != moved(self.clover)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn persist(path: &Path, directory: &File, receipt: &Receipt) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(snapshot::fd_path(directory))?;
    serde_json::to_writer(&mut temp, receipt).map_err(io::Error::other)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            io::Error::other("An existing recovery record must be resolved before further changes.")
        } else {
            e.error
        }
    })?;
    directory.sync_all()
}

fn load(path: &Path) -> io::Result<Receipt> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != 0
        || m.nlink() != 1
        || m.mode() & 0o7777 != 0o600
        || m.len() > 32_768
    {
        return Err(invalid());
    }
    let mut buf = Vec::new();
    f.take(32_769).read_to_end(&mut buf)?;
    if buf.len() > 32_768 {
        return Err(invalid());
    }
    serde_json::from_slice(&buf).map_err(io::Error::other)
}

fn encode(values: &[u16]) -> Vec<u8> {
    7_u32
        .to_le_bytes()
        .into_iter()
        .chain(values.iter().flat_map(|v| v.to_le_bytes()))
        .collect()
}

fn read_order(vars: &Path) -> io::Result<Vec<u8>> {
    let bytes = read(vars, "BootOrder", 4 + 2 * MAX_ORDER)?;
    order(&bytes)?;
    Ok(bytes)
}

fn check(vars: &Path, expected: &[u16], receipt: &Receipt) -> io::Result<()> {
    if Evidence::read(vars, &receipt.before)? != receipt.evidence
        || read_order(vars)? != encode(expected)
    {
        return Err(changed());
    }
    Ok(())
}

fn commit(
    vars: &Path,
    before: &[u16],
    after: &[u16],
    receipt: &Receipt,
    write: &mut impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    check(vars, before, receipt)?;
    write(&encode(after))?;
    check(vars, after, receipt)
}

fn restore(
    vars: &Path,
    receipt: &Receipt,
    write: &mut impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<bool> {
    if read_order(vars)? == encode(&receipt.before) {
        check(vars, &receipt.before, receipt)?;
        return Ok(false);
    }
    commit(vars, &receipt.after, &receipt.before, receipt, write)?;
    Ok(true)
}

fn variable(vars: &Path) -> PathBuf {
    vars.join(format!("BootOrder-{GUID}"))
}

fn write_uefi(vars: &Path, contents: &[u8]) -> io::Result<()> {
    let path = variable(vars);
    let mut f = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.is_file() || f.metadata()?.len() != contents.len() as u64 {
        return Err(changed());
    }
    // efivarfs consumes the attributes and complete variable in one syscall.
    // A partial write is never retried; the recovery record is retained.
    if f.write(contents)? != contents.len() {
        return Err(changed());
    }
    drop(f);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_exact_bytes_but_refuses_external_edits() {
        let vars = tempfile::tempdir().unwrap();
        let vars = vars.path();
        let path = variable(vars);
        let before = [1, 2, 3];
        let after = [3, 1, 2];
        fs::write(&path, encode(&before)).unwrap();
        for id in before {
            fs::write(vars.join(format!("Boot{id:04X}-{GUID}")), id.to_le_bytes()).unwrap();
        }
        let next = vars.join(format!("BootNext-{GUID}"));
        let next_data = [7, 0, 0, 0, 2, 0];
        fs::write(&next, next_data).unwrap();
        let receipt = Receipt {
            boot: "fixture".into(),
            clover: 3,
            before: before.to_vec(),
            after: after.to_vec(),
            evidence: Evidence::read(vars, &before).unwrap(),
        };
        receipt.validate().unwrap();
        let mut write = |bytes: &[u8]| fs::write(&path, bytes);
        assert!(!restore(vars, &receipt, &mut write).unwrap());
        commit(vars, &before, &after, &receipt, &mut write).unwrap();
        assert_eq!(fs::read(&next).unwrap(), next_data);
        fs::write(&next, [7, 0, 0, 0, 1, 0]).unwrap();
        assert!(restore(vars, &receipt, &mut write).is_err());
        assert_eq!(read_order(vars).unwrap(), encode(&after));
        fs::write(&next, next_data).unwrap();
        fs::write(&path, encode(&[1, 3, 2])).unwrap();
        assert!(restore(vars, &receipt, &mut write).is_err());
        fs::write(&path, encode(&after)).unwrap();
        assert!(restore(vars, &receipt, &mut write).unwrap());
        assert_eq!(read_order(vars).unwrap(), encode(&before));
        assert!(!restore(vars, &receipt, &mut write).unwrap());
    }
}
