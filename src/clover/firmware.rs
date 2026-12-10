//! Read-only UEFI inventory. An entry pointing at a loader is not proof that it boots.
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
};

const VARIABLES: &str = "/sys/firmware/efi/efivars";
const GUID: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
const MAX_ORDER: usize = 128;
const CLOVER: &str = "\\EFI\\CLOVER\\CLOVERX64.EFI";
const WINDOWS: &str = "\\EFI\\MICROSOFT\\BOOT\\BOOTMGFW.EFI";
const STEAMOS: &str = "\\EFI\\STEAMOS\\STEAM.EFI";
const FALLBACK: &str = "\\EFI\\BOOT\\BOOTX64.EFI";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loader {
    Clover,
    Windows,
    SteamOs,
    Fallback,
    Other,
}

#[derive(Debug, PartialEq, Eq)]
pub struct OptionInfo {
    pub active: bool,
    pub loader: Loader,
    pub partition_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u16,
    pub option: Option<OptionInfo>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Inventory {
    pub current: Option<u16>,
    pub next: Option<u16>,
    pub ordered: Vec<Entry>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid firmware variable.")
}

fn read(root: &Path, name: &str, limit: usize) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(root.join(format!("{name}-{GUID}")))?;
    if !file.metadata()?.is_file() {
        return Err(invalid());
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(invalid());
    }
    Ok(data)
}

fn payload(bytes: &[u8], attributes: u32) -> io::Result<&[u8]> {
    if bytes.get(..4) != Some(attributes.to_le_bytes().as_slice()) {
        return Err(invalid());
    }
    Ok(&bytes[4..])
}

fn word(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn number(root: &Path, name: &str, attributes: u32) -> io::Result<Option<u16>> {
    match read(root, name, 6) {
        Ok(bytes) => match payload(&bytes, attributes)? {
            [a, b] => Ok(Some(u16::from_le_bytes([*a, *b]))),
            _ => Err(invalid()),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn order(bytes: &[u8]) -> io::Result<Vec<u16>> {
    let bytes = payload(bytes, 7)?;
    if bytes.is_empty() || bytes.len() % 2 != 0 || bytes.len() > 2 * MAX_ORDER {
        return Err(invalid());
    }
    let mut ids = Vec::new();
    for id in bytes.chunks_exact(2).map(word) {
        if ids.contains(&id) {
            return Err(invalid());
        }
        ids.push(id);
    }
    Ok(ids)
}

fn guid(bytes: &[u8]) -> String {
    let arr: [u8; 16] = bytes.try_into().expect("fixed-sized GUID node");
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = arr;
    format!(
        "{d:02x}{c:02x}{b:02x}{a:02x}-{f:02x}{e:02x}-{h:02x}{g:02x}-{i:02x}{j:02x}-{k:02x}{l:02x}{m:02x}{n:02x}{o:02x}{p:02x}"
    )
}

fn parse_option(bytes: &[u8]) -> Option<OptionInfo> {
    let data = payload(bytes, 7).ok()?;
    let hdr = data.get(..6)?;
    let active = hdr[0] & 1 == 1;
    let length = usize::from(word(&hdr[4..6]));
    let description = &data[6..];
    let end = description
        .chunks_exact(2)
        .position(|unit| unit == [0, 0])?;
    let offset = 2 * (end + 1);
    let mut nodes = description.get(offset..offset + length)?;
    let mut path = String::new();
    let mut partition_id = None;
    while let Some(node) = nodes.get(..4) {
        let length = usize::from(word(&node[2..4]));
        if length < 4 {
            return None;
        }
        let (node, rest) = nodes.split_at_checked(length)?;
        match (node[0], node[1]) {
            (4, 1) if length == 42 && node[40..42] == [2, 2] => {
                // Do not mix multiple disk signatures in a single diagnosis.
                if !path.is_empty() || partition_id.is_some() || node[24..40] == [0; 16] {
                    return None;
                }
                partition_id = Some(guid(&node[24..40]));
            }
            (4, 1) if length == 42 && path.is_empty() => {}
            (4, 1) => return None,
            (4, 4) => {
                let content = &node[4..];
                if content.len() < 2
                    || content.len() % 2 != 0
                    || content[content.len() - 2..] != [0, 0]
                {
                    return None;
                }
                let seg = String::from_utf16(
                    &content[..content.len() - 2]
                        .chunks_exact(2)
                        .map(word)
                        .collect::<Vec<_>>(),
                )
                .ok()?;
                if path.len() + seg.len() > 1024 || seg.chars().any(char::is_control) {
                    return None;
                }
                path.push_str(&seg);
            }
            (0x7f, 0xff) if length == 4 && rest.is_empty() => {
                let loader = match path.replace('/', "\\").to_ascii_uppercase().as_str() {
                    CLOVER => Loader::Clover,
                    WINDOWS => Loader::Windows,
                    STEAMOS => Loader::SteamOs,
                    FALLBACK => Loader::Fallback,
                    _ => Loader::Other,
                };
                return Some(OptionInfo {
                    active,
                    loader,
                    partition_id,
                });
            }
            (0x7f, _) => return None, // an ambiguous multi-instance or invalid path
            _ if !path.is_empty() => return None,
            _ => {}
        }
        nodes = rest;
    }
    None
}

fn inventory(root: &Path) -> io::Result<Inventory> {
    let read_order = || read(root, "BootOrder", 4 + 2 * MAX_ORDER);
    let original = read_order()?;
    let current = number(root, "BootCurrent", 6)?;
    let next = number(root, "BootNext", 7)?;
    let ordered = order(&original)?
        .into_iter()
        .map(|id| Entry {
            id,
            option: read(root, &format!("Boot{id:04X}"), 64 * 1024)
                .ok()
                .and_then(|data| parse_option(&data)),
        })
        .collect();
    if original != read_order()?
        || current != number(root, "BootCurrent", 6)?
        || next != number(root, "BootNext", 7)?
    {
        return Err(io::Error::other(
            "Firmware order changed while reading; retry.",
        ));
    }
    Ok(Inventory {
        current,
        next,
        ordered,
    })
}

pub fn inspect() -> io::Result<Inventory> {
    let dir: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(VARIABLES)?;
    let fd = dir.as_raw_fd();
    let mut status = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(fd, status.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { status.assume_init() }.f_type as u64 != 0xde5e81e4 {
        return Err(invalid());
    }
    inventory(Path::new(&format!("/proc/self/fd/{fd}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn boot_option(path: &str, active: bool) -> Vec<u8> {
        let path: Vec<_> = path
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut out = vec![7, 0, 0, 0, active as u8, 0, 0, 0];
        out.extend(((42 + 4 + path.len() + 4) as u16).to_le_bytes());
        // Firmware description is intentionally ignored, even if it says another OS.
        out.extend(
            "Windows Boot Manager\u{202e}"
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes),
        );
        let mut disk = [0; 42];
        disk[..4].copy_from_slice(&[4, 1, 42, 0]);
        disk[24..40].copy_from_slice(&[
            0x33, 0x22, 0x11, 0, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
            0xff,
        ]);
        disk[40..42].copy_from_slice(&[2, 2]);
        out.extend(disk);
        out.extend([4, 4]);
        out.extend(((4 + path.len()) as u16).to_le_bytes());
        out.extend(path);
        out.extend([0x7f, 0xff, 4, 0]);
        out
    }

    #[test]
    fn reads_order_markers_and_classifies_exact_loader_bytes_not_labels() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let write = |name: &str, bytes: &[u8]| {
            fs::write(root.join(format!("{name}-{GUID}")), bytes).unwrap()
        };
        write("BootOrder", &[7, 0, 0, 0, 2, 0, 9, 0, 1, 0]);
        write("BootNext", &[7, 0, 0, 0, 1, 0]);
        write("BootCurrent", &[6, 0, 0, 0, 9, 0]);
        write("Boot0002", &boot_option("/efi/clover/CloverX64.efi", false));
        write("Boot0009", &boot_option(STEAMOS, true));
        let got = inventory(root).unwrap();
        assert_eq!(got.current, Some(9));
        assert_eq!(got.next, Some(1));
        assert_eq!(
            got.ordered.iter().map(|e| e.id).collect::<Vec<_>>(),
            [2, 9, 1]
        );
        let first = got.ordered[0].option.as_ref().unwrap();
        assert_eq!(first.loader, Loader::Clover);
        assert!(!first.active);
        assert_eq!(
            first.partition_id.as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );
        assert_eq!(
            got.ordered[1].option.as_ref().unwrap().loader,
            Loader::SteamOs
        );
        assert!(got.ordered[2].option.is_none());
        write("BootOrder", &[7, 0, 0, 0, 2, 0, 2, 0]);
        assert!(inventory(root).is_err());
        write("BootOrder", &[7, 0, 0, 0, 2, 0]);
        write("BootNext", &[7, 0, 0, 0, 1]);
        assert!(inventory(root).is_err());
    }

    #[test]
    fn rejects_missing_end_wrong_attributes_and_multi_instance() {
        let mut bytes = boot_option(WINDOWS, true);
        assert_eq!(parse_option(&bytes).unwrap().loader, Loader::Windows);
        let end = bytes.len() - 3;
        bytes[end] = 1;
        assert!(parse_option(&bytes).is_none());
        let mut bytes = boot_option(CLOVER, true);
        bytes.pop();
        assert!(parse_option(&bytes).is_none());
        bytes[0] = 6;
        assert!(parse_option(&bytes).is_none());
        assert_eq!(
            parse_option(&boot_option("/foo/cloverx64.efi", true))
                .unwrap()
                .loader,
            Loader::Other
        );
    }
}
