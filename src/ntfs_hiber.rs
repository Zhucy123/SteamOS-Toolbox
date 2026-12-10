//! Positive-only marker inspection based on NTFS-3G's hiberfil check.
//! Only a fixed root filename and its initial four bytes are inspected.
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::OpenOptionsExt,
    },
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker {
    Found,
    Missing,
    Unknown,
}

impl Marker {
    pub(crate) fn report(self) -> &'static str {
        match self {
            Self::Found => {
                "Windows hibernation marker found. Keep this volume read-only; fully shut down Windows before any write attempt."
            }
            Self::Missing => {
                "No root hiberfil.sys was found. This does not rule out a Windows hibernation or prove write safety."
            }
            Self::Unknown => {
                "No recognized hibernation signature, or the header is incomplete. This does not prove write safety."
            }
        }
    }
}

fn invalid() -> io::Error {
    io::Error::other("Cannot safely identify the hibernation marker on this read-only mount.")
}

pub(crate) fn inspect(point: &Path, mount_id: u64) -> io::Result<Marker> {
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(point)?;
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", root.as_raw_fd()))?;
    let id = info
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:")?.trim().parse::<u64>().ok());
    let mut raw = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if id != Some(mount_id)
        || unsafe { libc::fstatvfs(root.as_raw_fd(), raw.as_mut_ptr()) } != 0
        || unsafe { raw.assume_init() }.f_flag & libc::ST_RDONLY == 0
    {
        return Err(invalid());
    }
    read_signature(&root)
}

fn read_signature(root: &File) -> io::Result<Marker> {
    let path = format!("/proc/self/fd/{}", root.as_raw_fd());
    let mut name = None;
    let mut entries = fs::read_dir(path)?;
    for entry in (&mut entries).take(8193) {
        let item = entry?.file_name();
        if item
            .as_encoded_bytes()
            .eq_ignore_ascii_case(b"hiberfil.sys")
        {
            if name.replace(item).is_some() {
                return Err(invalid());
            }
        }
    }
    // Avoid treating a bounded partial scan as proof the entry is missing.
    if entries.next().is_some() {
        return Err(invalid());
    }
    let Some(name) = name else {
        return Ok(Marker::Missing);
    };

    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    // BENEATH | NO_SYMLINKS | NO_MAGICLINKS | NO_XDEV
    let how = How {
        flags: (libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC) as u64,
        mode: 0,
        resolve: 0x08 | 0x04 | 0x02 | 0x01,
    };
    let leaf = CString::new(name.as_encoded_bytes())?;
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            leaf.as_ptr(),
            &how,
            size_of::<How>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut file = unsafe { File::from_raw_fd(fd as i32) };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(invalid());
    }
    if meta.len() < 4 {
        return Ok(Marker::Unknown);
    }
    let mut header = [0; 4];
    file.read_exact(&mut header)?;
    if matches!(&header, b"hibr" | b"HIBR") {
        Ok(Marker::Found)
    } else {
        Ok(Marker::Unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a fresh test-only NTFS volume mounted read-only"]
    fn synthetic_marker_on_real_read_only_ntfs() {
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        let target =
            std::path::PathBuf::from(std::env::var_os("TOOLBOX_TEST_NTFS_HIBER_MOUNT").unwrap());
        assert!(target.starts_with(std::path::PathBuf::from(
            std::env::var_os("RUNNER_TEMP").unwrap()
        )));
        assert_eq!(target.file_name().unwrap(), "mounted");
        let root = File::open(&target).unwrap();
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", root.as_raw_fd())).unwrap();
        let mount_id = info
            .lines()
            .find_map(|line| line.strip_prefix("mnt_id:")?.trim().parse::<u64>().ok())
            .unwrap();
        assert_eq!(inspect(&target, mount_id).unwrap(), Marker::Found);
        assert!(inspect(&target, mount_id + 1).is_err());
    }

    #[test]
    fn handles_only_the_marker_without_following_links_or_confirming_cleanliness() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let root = File::open(dir).unwrap();
        assert_eq!(read_signature(&root).unwrap(), Marker::Missing);
        let hiber = dir.join("HiberFil.Sys");
        fs::write(&hiber, b"Hi").unwrap();
        assert_eq!(read_signature(&root).unwrap(), Marker::Unknown);
        fs::write(&hiber, b"HIBRfixture").unwrap();
        assert_eq!(read_signature(&root).unwrap(), Marker::Found);
        fs::write(&hiber, b"WAKEfixture").unwrap();
        assert_eq!(read_signature(&root).unwrap(), Marker::Unknown);
        fs::write(dir.join("hiberfil.sys"), b"hibrfixture").unwrap();
        assert!(read_signature(&root).is_err());
        fs::remove_file(&hiber).unwrap();
        fs::remove_file(dir.join("hiberfil.sys")).unwrap();
        std::os::unix::fs::symlink(dir.join("outside"), &hiber).unwrap();
        assert!(read_signature(&root).is_err());
        assert!(inspect(dir, 0).is_err());
    }
}
