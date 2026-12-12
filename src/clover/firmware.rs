//! Read-only UEFI inventory. An entry pointing at a loader is not proof that it boots.
use super::{Request, release, snapshot};
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

mod transaction;
pub use transaction::Operation as OrderOperation;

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

fn open_variables() -> io::Result<File> {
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
    Ok(dir)
}

pub fn inspect() -> io::Result<Inventory> {
    let dir = open_variables()?;
    inventory(&snapshot::fd_path(&dir))
}

/// A read-only reorder proposal for one already-existing, verified entry.
#[derive(Debug, PartialEq, Eq)]
pub struct OrderPlan {
    pub clover: u16,
    pub before: Vec<u16>,
    pub after: Vec<u16>,
    pub next: Option<u16>,
}

pub(super) fn valid_guid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(offset, byte)| {
            if [8, 13, 18, 23].contains(&offset) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
        && id != "00000000-0000-0000-0000-000000000000"
}

fn certified_esp_record(text: &str) -> io::Result<String> {
    const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    fn field<'a>(text: &'a str, key: &str) -> io::Result<&'a str> {
        let mut values = text.lines().filter_map(|line| line.strip_prefix(key));
        let first = values.next().ok_or_else(invalid)?;
        if values.next().is_some() {
            return Err(invalid());
        }
        Ok(first)
    }
    let id = field(text, "E:ID_PART_ENTRY_UUID=")?;
    if !valid_guid(id)
        || field(text, "E:ID_PART_ENTRY_SCHEME=")? != "gpt"
        || !field(text, "E:ID_PART_ENTRY_TYPE=")?.eq_ignore_ascii_case(ESP_TYPE)
    {
        return Err(io::Error::other(
            "The mounted device is not identified as a GPT ESP.",
        ));
    }
    Ok(id.to_ascii_lowercase())
}

fn esp_udev(esp: &File) -> io::Result<String> {
    let device = esp.metadata()?.dev();
    let name = format!(
        "/run/udev/data/b{}:{}",
        libc::major(device),
        libc::minor(device)
    );
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(name)?;
    let metadata = f.metadata()?;
    if !metadata.is_file() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
        return Err(invalid());
    }
    let mut text = String::new();
    f.take(32 * 1024 + 1).read_to_string(&mut text)?;
    if text.len() > 32 * 1024 {
        return Err(invalid());
    }
    Ok(text)
}

fn esp_id(esp: &File) -> io::Result<String> {
    certified_esp_record(&esp_udev(esp)?)
}

#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StableEsp {
    pub(super) partition: String,
    fat_volume: String,
}

fn stable_esp_record(text: &str) -> io::Result<StableEsp> {
    let get = |key: &str| {
        let mut values = text.lines().filter_map(|line| line.strip_prefix(key));
        let result = values.next().ok_or_else(invalid)?;
        if values.next().is_some() {
            return Err(invalid());
        }
        Ok(result)
    };
    let fat = get("E:ID_FS_UUID=")?;
    if get("E:ID_FS_TYPE=")? != "vfat"
        || fat.len() != 9
        || fat == "0000-0000"
        || !fat.bytes().enumerate().all(|(i, b)| {
            if i == 4 {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err(invalid());
    }
    Ok(StableEsp {
        partition: certified_esp_record(text)?,
        fat_volume: fat.to_ascii_uppercase(),
    })
}

pub(super) fn stable_esp(esp: &File) -> io::Result<StableEsp> {
    stable_esp_record(&esp_udev(esp)?)
}

pub(super) fn checked_loader(esp: &File) -> io::Result<()> {
    let efi = snapshot::named_dir(esp, "EFI")?;
    let dir = snapshot::named_dir(&efi, "CLOVER")?;
    let bytes = snapshot::bounded(&dir, OsStr::new("CLOVERX64.efi"), release::LOADER_LEN)?;
    if !release::official_loader(&bytes) {
        return Err(io::Error::other(
            "The selected ESP does not contain the exact supported official Clover loader.",
        ));
    }
    Ok(())
}

fn propose(inv: &Inventory, partition: &str) -> io::Result<OrderPlan> {
    let mut clover = None;
    for entry in &inv.ordered {
        let option = entry.option.as_ref().ok_or_else(|| {
            io::Error::other("An ordered firmware entry cannot be read and classified.")
        })?;
        if option.loader == Loader::Clover
            && option.partition_id.as_deref() == Some(partition)
            && (!option.active || clover.replace(entry.id).is_some())
        {
            return Err(io::Error::other(
                "Clover is inactive or ambiguous on the selected partition.",
            ));
        }
    }
    let clover = clover.ok_or_else(|| {
        io::Error::other("No active existing Clover entry matches the selected GPT ESP.")
    })?;
    let before = inv.ordered.iter().map(|entry| entry.id).collect::<Vec<_>>();
    let mut after = Vec::with_capacity(before.len());
    after.push(clover);
    after.extend(before.iter().copied().filter(|entry| *entry != clover));
    Ok(OrderPlan {
        clover,
        before,
        after,
        next: inv.next,
    })
}

/// Restrict evidence to the explicitly selected standard mount, the system udev
/// record keyed by its device, and a fresh read of the real EFI variables.
/// This entry point has no firmware or disk write path.
pub fn plan_first(mount: &str) -> io::Result<OrderPlan> {
    let mount = Path::new(Request::standard(mount).map_err(io::Error::other)?);
    let esp = snapshot::esp_root(mount)?;
    let metadata = esp.metadata()?;
    let partition = esp_id(&esp)?;
    checked_loader(&esp)?;
    let firmware = inspect()?;
    let now = snapshot::esp_root(mount)?.metadata()?;
    if (metadata.dev(), metadata.ino()) != (now.dev(), now.ino()) || esp_id(&esp)? != partition {
        return Err(io::Error::other("The selected EFI mount changed; retry."));
    }
    checked_loader(&esp)?;
    if firmware != inspect()? {
        return Err(io::Error::other(
            "Firmware boot options changed while checking; retry.",
        ));
    }
    propose(&firmware, &partition)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn stable_esp_requires_independent_nonzero_gpt_and_fat_identifiers() {
        let record = "E:ID_PART_ENTRY_SCHEME=gpt\nE:ID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b\nE:ID_PART_ENTRY_UUID=7ae05710-01b7-41e5-acab-e0bdd04174a7\nE:ID_FS_TYPE=vfat\nE:ID_FS_UUID=ab12-34CF\n";
        let id = stable_esp_record(record).unwrap();
        assert_eq!(id.fat_volume, "AB12-34CF");
        assert_eq!(
            id,
            stable_esp_record(&record.replace("ab12-34CF", "AB12-34CF")).unwrap()
        );
        assert_ne!(
            id,
            stable_esp_record(&record.replace("ab12-34CF", "ab12-34ce")).unwrap()
        );
        for invalid in [
            record.replace("ab12-34CF", "0000-0000"),
            record.replace("vfat", "ntfs"),
            format!("{record}E:ID_FS_UUID=0123-ABCD\n"),
            record.replace("gpt", "dos"),
        ] {
            assert!(stable_esp_record(&invalid).is_err());
        }
    }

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
    fn order_plan_preserves_every_other_entry_and_rejects_ambiguous_targets() {
        let target = "00112233-4455-6677-8899-aabbccddeeff";
        let option = |id, data: Vec<u8>| Entry {
            id,
            option: parse_option(&data),
        };
        let mut inv = Inventory {
            current: Some(3),
            next: Some(9),
            ordered: vec![
                option(3, boot_option(STEAMOS, true)),
                option(9, boot_option(WINDOWS, true)),
                option(4, boot_option(CLOVER, true)),
                option(22, boot_option(FALLBACK, true)),
            ],
        };
        let plan = propose(&inv, target).unwrap();
        assert_eq!(plan.before, [3, 9, 4, 22]);
        assert_eq!(plan.after, [4, 3, 9, 22]);
        assert_eq!(plan.next, Some(9));
        assert!(propose(&inv, "ffffffff-ffff-ffff-ffff-ffffffffffff").is_err());
        inv.ordered.push(option(5, boot_option(CLOVER, true)));
        assert!(propose(&inv, target).is_err());
        inv.ordered.pop();
        inv.ordered[2].option.as_mut().unwrap().active = false;
        assert!(propose(&inv, target).is_err());
        inv.ordered[2].option.as_mut().unwrap().active = true;
        inv.ordered[1].option = None;
        assert!(propose(&inv, target).is_err());
    }

    #[test]
    fn udev_evidence_requires_one_valid_nonzero_gpt_esp_identity() {
        let pattern = "E:ID_PART_ENTRY_UUID=00112233-4455-6677-8899-AABBCCDDEEFF\nE:ID_PART_ENTRY_SCHEME=gpt\nE:ID_PART_ENTRY_TYPE=C12A7328-F81F-11D2-BA4B-00A0C93EC93B\n";
        assert_eq!(
            certified_esp_record(pattern).unwrap(),
            "00112233-4455-6677-8899-aabbccddeeff"
        );
        assert!(certified_esp_record(&format!("{pattern}E:ID_PART_ENTRY_SCHEME=dos\n")).is_err());
        assert!(certified_esp_record(&pattern.replace("=gpt", "=dos")).is_err());
        assert!(certified_esp_record(&pattern.replace("C12A", "FFAA")).is_err());
        assert!(
            certified_esp_record(&pattern.replace(
                "00112233-4455-6677-8899-AABBCCDDEEFF",
                "00000000-0000-0000-0000-000000000000"
            ))
            .is_err()
        );
        assert!(plan_first("/tmp/not-an-esp").is_err());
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
