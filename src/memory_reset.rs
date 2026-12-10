//! Coordinated opt-in reset of only the Toolbox's next-boot memory settings.
//! Separate component locks and checks remain authoritative during apply.
use crate::{cryo_memory, swap_system, zram_system};
use std::{fmt, io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Swap,
    Zram,
    Cryo,
}

const ORDER: [Target; 3] = [Target::Swap, Target::Zram, Target::Cryo];

impl Target {
    fn label(self) -> &'static str {
        match self {
            Self::Swap => "disk swap registration",
            Self::Zram => "ZRAM profile",
            Self::Cryo => "Cryo-style profile",
        }
    }

    fn checked(self, root: &Path, uid: u32) -> io::Result<bool> {
        match self {
            Self::Swap => swap_system::reset_candidate(root, uid),
            Self::Zram => zram_system::reset_candidate(root, uid),
            Self::Cryo => cryo_memory::reset_candidate(root, uid),
        }
    }

    fn reset(self, root: &Path, uid: u32) -> io::Result<()> {
        match self {
            Self::Swap => swap_system::rollback(root, uid),
            Self::Zram => zram_system::apply_at(root, uid, zram_system::Operation::Rollback),
            Self::Cryo => cryo_memory::Operation::Rollback.apply_in(root, uid),
        }
    }
}

#[derive(Debug)]
pub struct Report {
    selected: Vec<Target>,
    applied: bool,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for target in ORDER {
            let state = if self.selected.contains(&target) {
                if self.applied {
                    "reset"
                } else {
                    "eligible for next-boot reset"
                }
            } else {
                "no enabled Toolbox setting"
            };
            writeln!(f, "{}: {state}", target.label())?;
        }
        write!(f, "No live swap, kernel settings or services were changed.")
    }
}

pub fn run(apply: bool) -> io::Result<Report> {
    if apply && unsafe { libc::geteuid() } != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Only an administrator can reset next-boot profiles. No changes made.",
        ));
    }
    run_at(Path::new("/"), 0, apply)
}

fn run_at(root: &Path, uid: u32, apply: bool) -> io::Result<Report> {
    let mut selected = Vec::new();
    // Do not make a first change before all three locations are verified.
    for target in ORDER {
        match target.checked(root, uid) {
            Ok(true) => selected.push(target),
            Ok(false) => {}
            Err(error) => {
                return Err(io::Error::other(format!(
                    "Reset blocked at {}: {error}. No changes made.",
                    target.label(),
                )));
            }
        }
    }
    if apply {
        // These are different paths/locks and not one atomic operation. Each
        // action revalidates ownership, known contents and its exact target.
        for (i, target) in selected.iter().copied().enumerate() {
            if let Err(error) = target.reset(root, uid) {
                let finished = selected[..i]
                    .iter()
                    .map(|t| t.label())
                    .collect::<Vec<_>>()
                    .join(", ");
                let finished = if finished.is_empty() {
                    "none"
                } else {
                    &finished
                };
                return Err(io::Error::other(format!(
                    "Reset stopped at {}: {error}. Confirmed earlier changes: {finished}. Recheck the failed step before trying again; later steps were not run.",
                    target.label(),
                )));
            }
        }
    }
    Ok(Report {
        selected,
        applied: apply,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn grouped_reset_rejects_a_changed_profile_before_any_action_and_is_idempotent() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let uid = unsafe { libc::geteuid() };
        fs::create_dir_all(path.join("etc/systemd/system")).unwrap();
        fs::create_dir_all(path.join("etc/sysctl.d")).unwrap();
        let unrelated = path.join("etc/sysctl.d/50-vendor.conf");
        fs::write(&unrelated, b"vm.swappiness=50\n").unwrap();
        let link = swap_system::memory_reset_fixture(path, uid).unwrap();
        let active_swap_target = fs::read_link(&link).unwrap();
        let swap_unit = link.parent().unwrap().join(&active_swap_target);
        let swap_unit_bytes = fs::read(&swap_unit).unwrap();
        let cfg = path.join("etc/sysctl.d/90-steamos-toolbox-cryo.conf");
        cryo_memory::Operation::Stage.apply_in(path, uid).unwrap();
        zram_system::apply_at(
            path,
            uid,
            zram_system::Operation::Set(crate::zram::Profile::Conservative),
        )
        .unwrap();
        let zram = path.join("etc/systemd/zram-generator.conf.d/90-steamos-toolbox.conf");
        let zram_bytes = fs::read(&zram).unwrap();
        let before = run_at(path, uid, false).unwrap();
        assert_eq!(before.selected, ORDER);
        assert!(link.is_symlink() && zram.is_file() && cfg.is_file());
        let good = fs::read(&cfg).unwrap();
        fs::write(&cfg, b"externally edited").unwrap();
        assert!(
            run_at(path, uid, true)
                .unwrap_err()
                .to_string()
                .contains("No changes made.")
        );
        assert_eq!(fs::read_link(&link).unwrap(), active_swap_target);
        assert_eq!(fs::read(&zram).unwrap(), zram_bytes);
        assert_eq!(fs::read(&cfg).unwrap(), b"externally edited");
        fs::write(&cfg, good).unwrap();
        let parked = zram.with_file_name(".90-steamos-toolbox.parked");
        fs::write(&parked, b"unexpected backup").unwrap();
        assert!(run_at(path, uid, true).is_err());
        assert!(link.is_symlink() && cfg.is_file());
        fs::remove_file(&parked).unwrap();

        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../foreign.swap", &link).unwrap();
        assert!(run_at(path, uid, true).is_err());
        assert!(zram.is_file() && cfg.is_file());
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&active_swap_target, &link).unwrap();
        assert_eq!(run_at(path, uid, true).unwrap().selected, ORDER);
        assert!(!link.is_symlink() && !zram.exists() && !cfg.exists());
        assert_eq!(
            fs::read(zram.with_file_name(".90-steamos-toolbox.parked")).unwrap(),
            zram_bytes
        );
        assert_eq!(fs::read(swap_unit).unwrap(), swap_unit_bytes);
        assert_eq!(fs::read(unrelated).unwrap(), b"vm.swappiness=50\n");
        assert!(run_at(path, uid, true).unwrap().selected.is_empty());
    }
}
