//! Read-only evidence for showing Windows-specific tools. NTFS alone is not evidence.
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const GLOBAL_GUID: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
const WINDOWS_LOADER: &str = "\\EFI\\Microsoft\\Boot\\bootmgfw.efi";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    MountedLoader,
    FirmwareEntry,
    NotDetected,
    Unavailable,
}

impl State {
    pub fn detected(self) -> bool {
        matches!(self, Self::MountedLoader | Self::FirmwareEntry)
    }
}

pub fn inspect() -> State {
    if crate::clover::windows_loader_mounted().unwrap_or(false) {
        return State::MountedLoader;
    }
    entries(Path::new("/sys/firmware/efi/efivars"))
}

fn bounded(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Not a regular firmware file."));
    }
    let mut buf = Vec::new();
    file.take(cap + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > cap {
        return Err(io::Error::other("Firmware file exceeds limit."));
    }
    Ok(buf)
}

fn entries(root: &Path) -> State {
    let Ok(order) = bounded(&root.join(format!("BootOrder-{GLOBAL_GUID}")), 516) else {
        return State::Unavailable;
    };
    let Some(order) = order.get(4..) else {
        return State::Unavailable;
    };
    if order.len() % 2 != 0 || order.is_empty() {
        return State::Unavailable;
    }
    let mut unreadable = false;
    for id in order
        .chunks_exact(2)
        .map(|w| u16::from_le_bytes([w[0], w[1]]))
    {
        match bounded(
            &root.join(format!("Boot{id:04X}-{GLOBAL_GUID}")),
            128 * 1024,
        ) {
            Ok(data) if windows_load_option(&data) => return State::FirmwareEntry,
            Ok(_) => {}
            Err(_) => unreadable = true,
        }
    }
    if unreadable {
        State::Unavailable
    } else {
        State::NotDetected
    }
}

fn windows_load_option(data: &[u8]) -> bool {
    // efivarfs prepends four variable attributes; EFI_LOAD_OPTION then starts
    // with load attributes, path-list length and a NUL-terminated description.
    let Some(data) = data.get(4..) else {
        return false;
    };
    let Some(header) = data.get(..6) else {
        return false;
    };
    if u32::from_le_bytes(header[..4].try_into().unwrap()) & 1 == 0 {
        return false;
    }
    let length = u16::from_le_bytes(header[4..6].try_into().unwrap()) as usize;
    let description = &data[6..];
    let Some(nul) = description.chunks_exact(2).position(|c| c == [0, 0]) else {
        return false;
    };
    let offset = (nul + 1) * 2;
    let Some(mut nodes) = description.get(offset..offset + length) else {
        return false;
    };
    let mut path = String::new();
    while let Some(header) = nodes.get(..4) {
        let n = u16::from_le_bytes([header[2], header[3]]) as usize;
        if n < 4 || n > nodes.len() {
            return false;
        }
        match (header[0], header[1]) {
            (4, 4) => {
                let units = &nodes[4..n];
                if units.len() < 2 || units.len() % 2 != 0 || units[units.len() - 2..] != [0, 0] {
                    return false;
                }
                let mut words = units[..units.len() - 2]
                    .chunks_exact(2)
                    .map(|w| u16::from_le_bytes([w[0], w[1]]));
                let Ok(seg) = char::decode_utf16(&mut words).collect::<Result<String, _>>() else {
                    return false;
                };
                if seg.chars().any(char::is_control) || path.len() + seg.len() > 1024 {
                    return false;
                }
                path.push_str(&seg);
            }
            (0x7f, 0xff) if n == 4 && nodes.len() == 4 => {
                return path.replace('/', "\\").eq_ignore_ascii_case(WINDOWS_LOADER);
            }
            (0x7f, _) => return false,
            _ => {}
        }
        nodes = &nodes[n..];
    }
    false
}

pub(crate) fn looks_like_efi(path: &Path) -> bool {
    let Ok(mut file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let mut dos = [0_u8; 64];
    if file.read_exact(&mut dos).is_err() || &dos[..2] != b"MZ" {
        return false;
    }
    let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap());
    if !(64..=65536).contains(&offset) || file.seek(SeekFrom::Start(offset.into())).is_err() {
        return false;
    }
    let mut pe = [0_u8; 96];
    file.read_exact(&mut pe).is_ok()
        && &pe[..4] == b"PE\0\0"
        && matches!(u16::from_le_bytes([pe[24], pe[25]]), 0x10b | 0x20b)
        && u16::from_le_bytes([pe[92], pe[93]]) == 10 // EFI application subsystem
}

#[cfg(test)]
mod tests {
    use super::*;
    fn boot_option(path: &str, label: &str, active: bool) -> Vec<u8> {
        let file = path
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut bytes = vec![7, 0, 0, 0, active as u8, 0, 0, 0];
        bytes.extend_from_slice(&((file.len() + 8) as u16).to_le_bytes());
        bytes.extend(label.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        bytes.extend([4, 4]);
        bytes.extend_from_slice(&((file.len() + 4) as u16).to_le_bytes());
        bytes.extend(file);
        bytes.extend([0x7f, 0xff, 4, 0]);
        bytes
    }

    #[test]
    fn windows_recognition_depends_on_boot_path_not_label_or_ntfs() {
        assert!(windows_load_option(&boot_option(
            WINDOWS_LOADER,
            "Windows on SSD",
            true
        )));
        assert!(!windows_load_option(&boot_option(
            "\\EFI\\BOOT\\BOOTX64.EFI",
            "Windows Boot Manager",
            true
        )));
        assert!(!windows_load_option(&boot_option(
            WINDOWS_LOADER,
            "Windows",
            false
        )));
        let mut truncated = boot_option(WINDOWS_LOADER, "Windows", true);
        truncated.pop();
        assert!(!windows_load_option(&truncated));
    }

    #[test]
    fn uses_only_ordered_firmware_entries_and_distinguishes_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(entries(root), State::Unavailable);
        fs::write(
            root.join(format!("BootOrder-{GLOBAL_GUID}")),
            [7, 0, 0, 0, 2, 0],
        )
        .unwrap();
        fs::write(
            root.join(format!("Boot0001-{GLOBAL_GUID}")),
            boot_option(WINDOWS_LOADER, "Windows", true),
        )
        .unwrap();
        fs::write(
            root.join(format!("Boot0002-{GLOBAL_GUID}")),
            boot_option("\\EFI\\steamcl.efi", "SteamOS", true),
        )
        .unwrap();
        assert_eq!(entries(root), State::NotDetected);
        fs::write(
            root.join(format!("Boot0002-{GLOBAL_GUID}")),
            boot_option(WINDOWS_LOADER, "Win", true),
        )
        .unwrap();
        assert_eq!(entries(root), State::FirmwareEntry);
    }
}
