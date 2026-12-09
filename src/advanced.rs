//! Read-only prerequisites for features that used to make privileged system changes.
use std::{fs, path::Path};

#[derive(Debug)]
pub struct Status {
    pub uefi: bool,
    pub efi_variables: bool,
    pub swap_files: Option<usize>,
    pub swap_partitions: Option<usize>,
    pub zram: bool,
    pub mounted_ntfs: Option<usize>,
    pub configured_ntfs: Option<usize>,
}

fn swap_counts(text: &str) -> Option<(usize, usize)> {
    let mut lines = text.lines();
    let header = lines.next()?;
    if !header.starts_with("Filename") {
        return None;
    }
    let (mut files, mut partitions) = (0, 0);
    for row in lines {
        let columns: Vec<_> = row.split_ascii_whitespace().collect();
        match columns.get(columns.len().checked_sub(4)?)? {
            &"file" => files += 1,
            &"partition" => partitions += 1,
            _ => return None,
        }
    }
    Some((files, partitions))
}

fn ntfs(s: &str) -> bool {
    matches!(s, "ntfs" | "ntfs3" | "ntfs-3g" | "fuse.ntfs-3g")
}

fn mounted_ntfs(mountinfo: &str) -> usize {
    mountinfo
        .lines()
        .filter_map(|line| line.split_once(" - ").map(|(_, fs)| fs))
        .filter_map(|f| f.split_ascii_whitespace().next())
        .filter(|s| ntfs(s))
        .count()
}

fn fstab_ntfs(fstab: &str) -> usize {
    fstab
        .lines()
        .filter_map(|line| {
            let line = line.split_once('#').map_or(line, |(prefix, _)| prefix);
            line.split_ascii_whitespace().nth(2)
        })
        .filter(|s| ntfs(s))
        .count()
}

pub fn inspect() -> Status {
    let swaps = fs::read_to_string("/proc/swaps")
        .ok()
        .and_then(|text| swap_counts(&text));
    Status {
        uefi: Path::new("/sys/firmware/efi").is_dir(),
        efi_variables: Path::new("/sys/firmware/efi/efivars")
            .read_dir()
            .is_ok_and(|mut entries| entries.any(|e| e.is_ok())),
        swap_files: swaps.map(|p| p.0),
        swap_partitions: swaps.map(|p| p.1),
        zram: Path::new("/sys/block/zram0").is_dir(),
        mounted_ntfs: fs::read_to_string("/proc/self/mountinfo")
            .ok()
            .map(|text| mounted_ntfs(&text)),
        configured_ntfs: fs::read_to_string("/etc/fstab")
            .ok()
            .map(|text| fstab_ntfs(&text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_and_mount_diagnostics_report_counts_without_device_paths() {
        assert_eq!(
            swap_counts(
                "Filename Type Size Used Priority\n/swapfile file 100 20 -2\n/dev/zram0 partition 100 20 100"
            ),
            Some((1, 1))
        );
        assert_eq!(swap_counts("denied"), None);
        assert_eq!(
            mounted_ntfs(
                "1 2 0:1 / / rw - ext4 /dev/root rw\n3 2 8:1 / /media/a rw - ntfs3 /dev/sda1 rw"
            ),
            1
        );
        assert_eq!(
            fstab_ntfs("# /dev/sda1 /media/a ntfs3 defaults\nUUID=x /media/b ntfs-3g defaults 0 0"),
            1
        );
    }
}
