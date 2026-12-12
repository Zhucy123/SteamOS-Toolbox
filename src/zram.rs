//! Build a user-space draft; never writes to /etc, sysfs or active swap.
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Conservative,
    Balanced,
}

impl Profile {
    pub fn parse(s: &str) -> Result<Self, &'static str> {
        match s {
            "conservative" => Ok(Self::Conservative),
            "balanced" => Ok(Self::Balanced),
            _ => Err("Choose conservative or balanced."),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Conservative => "conservative",
            Self::Balanced => "balanced",
        }
    }

    pub fn cap_mib(self) -> u64 {
        match self {
            Self::Conservative => 2048,
            Self::Balanced => 4096,
        }
    }

    pub fn text(self) -> String {
        // zram-generator variables and return sizes are in MiB. Let the host choose
        // its compression algorithm rather than assuming a particular kernel build.
        format!(
            "# SteamOS Toolbox draft; not installed.\n[zram0]\nzram-size = min(ram / 2, {})\nswap-priority = 100\n",
            self.cap_mib()
        )
    }
}

pub fn generator_present() -> bool {
    [
        "/etc/systemd/system-generators/zram-generator",
        "/usr/lib/systemd/system-generators/zram-generator",
        "/usr/local/lib/systemd/system-generators/zram-generator",
        "/lib/systemd/system-generators/zram-generator",
    ]
    .iter()
    .any(|path| {
        fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn owned_dir(path: &Path, owner: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != owner || m.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "Draft directory must be a real user-owned directory not writable by other users.",
        ));
    }
    Ok(())
}

fn user_home() -> io::Result<PathBuf> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or(io::Error::other("Absolute HOME is required for export."))?;
    if uid() == 0 {
        return Err(io::Error::other("Run the Toolbox as a regular user."));
    }
    Ok(home)
}

pub fn destination(profile: Profile) -> io::Result<PathBuf> {
    let home = user_home()?.canonicalize()?;
    Ok(base(&home).join(format!("zram-{}.conf", profile.key())))
}

fn base(home: &Path) -> PathBuf {
    home.join(".steamos-toolbox-drafts")
}

pub fn export(profile: Profile) -> io::Result<PathBuf> {
    export_to_home(&user_home()?, profile, uid())
}

fn export_to_home(home: &Path, profile: Profile, owner: u32) -> io::Result<PathBuf> {
    let home = home.canonicalize()?;
    owned_dir(&home, owner)?;
    let drafts = base(&home);
    match fs::DirBuilder::new().mode(0o700).create(&drafts) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    owned_dir(&drafts, owner)?;
    let target = drafts.join(format!("zram-{}.conf", profile.key()));
    let mut stage = tempfile::NamedTempFile::new_in(&drafts)?;
    stage.write_all(profile.text().as_bytes())?;
    stage.as_file().sync_all()?;
    stage.persist_noclobber(&target).map_err(|e| e.error)?;
    Ok(target)
}

use std::os::unix::fs::DirBuilderExt;

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn draft_matches_profiles_and_does_not_replace_an_existing_file() {
        let h = tempfile::tempdir().unwrap();
        let low = export_to_home(h.path(), Profile::Conservative, uid()).unwrap();
        let high = export_to_home(h.path(), Profile::Balanced, uid()).unwrap();
        assert!(
            fs::read_to_string(low)
                .unwrap()
                .contains("min(ram / 2, 2048)")
        );
        fs::write(&high, "custom file").unwrap();
        assert_eq!(
            export_to_home(h.path(), Profile::Balanced, uid())
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(high).unwrap(), "custom file");
        assert!(Profile::parse("../test").is_err());
    }

    #[test]
    fn symlink_draft_directory_is_not_followed() {
        let h = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), base(h.path())).unwrap();
        assert!(export_to_home(h.path(), Profile::Balanced, uid()).is_err());
        assert_eq!(outside.path().read_dir().unwrap().count(), 0);
    }
}
