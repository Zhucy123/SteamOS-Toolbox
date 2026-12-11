//! Archive only the known Decky boot link, without running systemctl disable.
use super::{
    Assessment, FIELDS, FRAGMENT, MAX_BYTES, SYSTEM_DIR, UNIT, assess, fd_path, local_home,
    quiesce::{CGROUP_ROOT, EXTRA, backup_file, group_matches, observed_state},
    read_file, systemctl_clean_system, trusted_dir, valid_account, valid_home,
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

const WANTS: &str = "multi-user.target.wants";
const BACKUP: &str = ".steamos-toolbox-decky-boot-link";
const SAVED_LINK: &str = "enabled.link";
const QUERY: &[&str] = &[
    "--no-pager",
    "--no-ask-password",
    "show",
    "--all",
    FIELDS,
    EXTRA,
    "--property=WantedBy",
    UNIT,
];
const PATHS: &[&str] = &[
    "--no-pager",
    "--no-ask-password",
    "show",
    "--property=UnitPath",
    "--value",
];
const OFFLINE: &[&str] = &[
    "--no-pager",
    "--no-ask-password",
    "--root=/",
    "is-enabled",
    UNIT,
];

#[derive(Debug, PartialEq, Eq)]
struct Link {
    device: u64,
    inode: u64,
    target: PathBuf,
}

pub struct BootLinkOperation(String);

impl BootLinkOperation {
    pub fn parse(args: &[String]) -> Result<Self, &'static str> {
        let [action, owner] = args else {
            return Err("Expected decky-legacy retire-boot-link ACCOUNT.");
        };
        if action != "retire-boot-link" || !valid_account(owner) {
            return Err(
                "Expected decky-legacy retire-boot-link ACCOUNT with an ordinary local account name.",
            );
        }
        Ok(Self(owner.clone()))
    }

    pub fn describe(&self) -> String {
        format!(
            "Archive only the supported boot link for the stopped legacy Decky service for {}. This does not start a process, disable other units, or reload the manager.",
            self.0,
        )
    }

    pub fn apply(&self) -> io::Result<PathBuf> {
        if unsafe { libc::geteuid() } != 0 {
            return Err(io::Error::other("Administrator privileges required."));
        }
        trusted_dir(Path::new("/etc"), 0, 0o022)?;
        trusted_dir(Path::new("/etc/systemd"), 0, 0o022)?;
        let passwd = read_file(Path::new("/etc/passwd"), 0, 1024 * 1024)?.0;
        let home = local_home(&passwd, &self.0)
            .ok_or_else(|| io::Error::other("No unambiguous ordinary local account was found."))?;
        let area = trusted_dir(Path::new(SYSTEM_DIR), 0, 0o022)?;
        if unsafe { libc::flock(area.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::other(
                "A Toolbox service-file transaction is already active.",
            ));
        }
        retire_link(
            &area,
            0,
            &home,
            || systemctl_clean_system(QUERY),
            || {
                let (ok, out) = systemctl_clean_system(PATHS)?;
                if !ok {
                    return Err(io::Error::other(
                        "Could not confirm systemd unit search paths.",
                    ));
                }
                unit_paths(&out)
            },
            || systemctl_clean_system(OFFLINE),
            || group_matches(Path::new(CGROUP_ROOT), None),
        )?;
        Ok(Path::new(SYSTEM_DIR).join(BACKUP))
    }
}

fn unit_paths(output: &str) -> io::Result<Vec<PathBuf>> {
    let roots: Vec<&str> = output.split_ascii_whitespace().collect();
    if !(1..=64).contains(&roots.len())
        || !roots.contains(&SYSTEM_DIR)
        || !roots.iter().all(|p| valid_home(p))
    {
        return Err(io::Error::other("Unrecognized systemd unit search paths."));
    }
    Ok(roots.into_iter().map(PathBuf::from).collect())
}

fn read_link(path: &Path, owner: u32) -> io::Result<Link> {
    let before = fs::symlink_metadata(path)?;
    let target = fs::read_link(path)?;
    let after = fs::symlink_metadata(path)?;
    let id = |m: &fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.uid(),
            m.nlink(),
            m.ctime(),
            m.ctime_nsec(),
        )
    };
    if !before.is_symlink()
        || before.uid() != owner
        || before.nlink() != 1
        || id(&before) != id(&after)
        || !matches!(target.to_str(), Some(FRAGMENT | "../plugin_loader.service"))
    {
        return Err(io::Error::other(
            "The expected legacy boot link has an unsupported target or owner.",
        ));
    }
    Ok(Link {
        device: before.dev(),
        inode: before.ino(),
        target,
    })
}

fn check_links(roots: &[PathBuf], expected: &Link, owner: u32) -> io::Result<()> {
    let error =
        || io::Error::other("Unexpected Decky alias or dependency link; no boot link was moved.");
    let mut visited = BTreeSet::new();
    let mut remaining = 24_000usize;
    let mut found = false;
    for root in roots {
        let canonical = match root.canonicalize() {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let dir = trusted_dir(&canonical, owner, 0o022)?;
        let meta = dir.metadata()?;
        if !visited.insert((meta.dev(), meta.ino())) {
            continue;
        }
        let root_path = fd_path(&dir);
        for entry in fs::read_dir(&root_path)? {
            let entry = entry?;
            remaining = remaining.checked_sub(1).ok_or_else(error)?;
            let kind = entry.file_type()?;
            let name = entry.file_name();
            let is_dependency_dir = name.to_str().is_some_and(|name| {
                [".wants", ".requires", ".upholds"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
            });
            if is_dependency_dir {
                // A symlinked/foreign dependency directory is not safe to inspect.
                let child = trusted_dir(&root_path.join(&name), owner, 0o022)?;
                for link in fs::read_dir(fd_path(&child))? {
                    let link = link?;
                    remaining = remaining.checked_sub(1).ok_or_else(error)?;
                    let matches_name = link.file_name() == UNIT;
                    let is_link = link.file_type()?.is_symlink();
                    if matches_name
                        || (is_link
                            && fs::read_link(link.path())?
                                .file_name()
                                .is_some_and(|n| n == UNIT))
                    {
                        let current = read_link(&link.path(), owner).map_err(|_| error())?;
                        if !matches_name || current != *expected || found {
                            return Err(error());
                        }
                        found = true;
                    }
                }
            } else if kind.is_symlink()
                && (name == UNIT
                    || fs::read_link(entry.path())?
                        .file_name()
                        .is_some_and(|n| n == UNIT))
            {
                return Err(error());
            }
        }
    }
    if !found {
        return Err(error());
    }
    Ok(())
}

fn retire_link(
    area: &File,
    owner: u32,
    home: &Path,
    mut query: impl FnMut() -> io::Result<(bool, String)>,
    mut paths: impl FnMut() -> io::Result<Vec<PathBuf>>,
    mut offline: impl FnMut() -> io::Result<(bool, String)>,
    group_empty: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let base = fd_path(area);
    let unit = base.join(UNIT);
    let wants = trusted_dir(&base.join(WANTS), owner, 0o022)?;
    let link = fd_path(&wants).join(UNIT);
    let original = read_file(&unit, owner, MAX_BYTES)?;
    let expected = read_link(&link, owner)?;
    let verify = |(ok, out): (bool, String)| -> io::Result<String> {
        if assess(ok, &out, home, || Ok(original.0.clone())) != Assessment::NeedsDisable
            || observed_state(&out)? != (None, "enabled")
            || !out
                .lines()
                .any(|l| matches!(l, "WantedBy=" | "WantedBy=multi-user.target"))
            || read_file(&unit, owner, MAX_BYTES)? != original
        {
            return Err(io::Error::other(
                "No change: expected the exact stopped legacy unit and normal boot enablement.",
            ));
        }
        group_empty()?;
        Ok(out)
    };
    let verify_boot = |(ok, out): (bool, String)| -> io::Result<()> {
        if !ok || out.trim() != "enabled" {
            return Err(io::Error::other(
                "No change: boot link is not reported as enabled on disk.",
            ));
        }
        Ok(())
    };
    let before = verify(query()?)?;
    verify_boot(offline()?)?;
    let roots = paths()?;
    check_links(&roots, &expected, owner)?;

    let tmp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(&base)?;
    backup_file(&tmp.path().join(UNIT), original.0.as_bytes())?;
    backup_file(&tmp.path().join("before.state"), before.as_bytes())?;
    backup_file(
        &tmp.path().join("link-target"),
        expected.target.as_os_str().as_encoded_bytes(),
    )?;
    File::open(tmp.path())?.sync_all()?;
    let root = base.join(BACKUP);
    crate::safe_fs::rename_new(tmp.path(), &root)?;
    let _ = tmp.keep();
    area.sync_all()?;
    let saved = trusted_dir(&root, owner, 0o077)?;
    let destination = fd_path(&saved).join(SAVED_LINK);

    verify(query()?)?;
    verify_boot(offline()?)?;
    let new_wants = trusted_dir(&base.join(WANTS), owner, 0o022)?;
    let (one, two) = (wants.metadata()?, new_wants.metadata()?);
    if (one.dev(), one.ino()) != (two.dev(), two.ino())
        || read_link(&link, owner)? != expected
        || paths()? != roots
    {
        return Err(io::Error::other(
            "Boot state changed after backup; no link was moved.",
        ));
    }
    check_links(&roots, &expected, owner)?;
    crate::safe_fs::rename_new(&link, &destination)?;
    (|| {
        wants.sync_all()?;
        saved.sync_all()?;
        let (ok, out) = offline()?;
        if ok || out.trim() != "disabled"
            || read_link(&destination, owner)? != expected
            || read_file(&unit, owner, MAX_BYTES)? != original
        {
            return Err(io::Error::other("Could not confirm the exact disabled boot state on disk."));
        }
        Ok(())
    })().map_err(|e| io::Error::other(format!(
        "The link was archived, but verification failed: {e}. Backup retained at {SYSTEM_DIR}/{BACKUP}; no service was started or reloaded."
    )))
}

#[cfg(test)]
mod tests {
    use super::super::expected_template;
    use super::*;
    use std::{cell::Cell, os::unix::fs::symlink};

    fn state() -> String {
        format!(
            "LoadState=loaded\nActiveState=inactive\nSubState=dead\nUnitFileState=enabled\nFragmentPath={FRAGMENT}\nDropInPaths=\nNeedDaemonReload=no\nUser=root\nMainPID=0\nControlPID=0\nExecStart={{ path=/home/alex/homebrew/services/PluginLoader ; argv[]=/home/alex/homebrew/services/PluginLoader ; ignore_errors=no }}\nNames={UNIT}\nControlGroup=\nKillMode=process\nRequiredBy=\nRequisiteOf=\nBoundBy=\nConsistsOf=\nPropagatesStopTo=\nTriggeredBy=\nOnFailure=\nOnSuccess=\nWantedBy=multi-user.target\n"
        )
    }

    #[test]
    fn retires_only_one_verified_boot_link_without_changing_the_unit() {
        let t = tempfile::tempdir().unwrap();
        let system = t.path();
        let owner = unsafe { libc::geteuid() };
        let area = trusted_dir(system, owner, 0o022).unwrap();
        let data = expected_template("/home/alex", "INFO");
        fs::write(system.join(UNIT), &data).unwrap();
        fs::create_dir(system.join(WANTS)).unwrap();
        let link = system.join(WANTS).join(UNIT);
        symlink("../plugin_loader.service", &link).unwrap();
        let input = read_link(&link, owner).unwrap();
        let offline_checks = Cell::new(0);
        retire_link(
            &area,
            owner,
            Path::new("/home/alex"),
            || Ok((true, state())),
            || Ok(vec![system.to_path_buf()]),
            || {
                let seen = offline_checks.get();
                offline_checks.set(seen + 1);
                if seen < 2 {
                    assert!(link.is_symlink());
                    Ok((true, "enabled\n".into()))
                } else {
                    assert!(!link.is_symlink());
                    Ok((false, "disabled\n".into()))
                }
            },
            || Ok(()),
        )
        .unwrap();
        assert_eq!(offline_checks.get(), 3);
        assert_eq!(
            read_link(&system.join(BACKUP).join(SAVED_LINK), owner).unwrap(),
            input
        );
        assert_eq!(fs::read_to_string(system.join(UNIT)).unwrap(), data);
        assert_eq!(
            fs::read_to_string(system.join(BACKUP).join(UNIT)).unwrap(),
            data
        );
    }

    #[test]
    fn refuses_extra_aliases_wrong_state_and_conflicting_backups_without_moving_a_link() {
        let t = tempfile::tempdir().unwrap();
        let system = t.path();
        let owner = unsafe { libc::geteuid() };
        let area = trusted_dir(system, owner, 0o022).unwrap();
        fs::write(system.join(UNIT), expected_template("/home/alex", "DEBUG")).unwrap();
        fs::create_dir(system.join(WANTS)).unwrap();
        let link = system.join(WANTS).join(UNIT);
        symlink(FRAGMENT, &link).unwrap();
        let expected = read_link(&link, owner).unwrap();
        let attempt = |report: &str| {
            retire_link(
                &area,
                owner,
                Path::new("/home/alex"),
                || Ok((true, report.to_owned())),
                || Ok(vec![system.to_path_buf()]),
                || Ok((true, "enabled\n".into())),
                || Ok(()),
            )
        };
        let unwanted = system.join("foo.target.requires");
        fs::create_dir(&unwanted).unwrap();
        symlink("../plugin_loader.service", unwanted.join(UNIT)).unwrap();
        assert!(attempt(&state()).is_err());
        assert!(!system.join(BACKUP).exists());
        fs::remove_file(unwanted.join(UNIT)).unwrap();
        let alias = system.join("another.service");
        symlink("plugin_loader.service", &alias).unwrap();
        assert!(attempt(&state()).is_err());
        assert!(!system.join(BACKUP).exists());
        fs::remove_file(alias).unwrap();
        assert!(
            attempt(&state().replace("WantedBy=multi-user.target", "WantedBy=other.target"))
                .is_err()
        );
        assert!(!system.join(BACKUP).exists());
        fs::create_dir(system.join(BACKUP)).unwrap();
        fs::write(system.join(BACKUP).join("sentinel"), "keep").unwrap();
        assert!(attempt(&state()).is_err());
        assert_eq!(read_link(&link, owner).unwrap(), expected);
        assert_eq!(
            fs::read_to_string(system.join(BACKUP).join("sentinel")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn requires_the_persistent_unit_path_and_absolute_normal_search_roots() {
        assert!(
            unit_paths("/run/systemd/system /etc/systemd/system /usr/lib/systemd/system\n").is_ok()
        );
        assert!(unit_paths("/run/systemd/system").is_err());
        assert!(unit_paths("/etc/systemd/system ../../home").is_err());
    }
}
