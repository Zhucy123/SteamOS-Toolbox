//! A bounded, read-only NTFS 3.1 metadata check. No journal or file contents.
//! See NTFS-3G layout.h for VOLUME_INFORMATION and Linux-NTFS layout notes.
use std::{fs::File, io, os::unix::fs::FileExt};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Flags(u16);

impl Flags {
    pub(crate) fn report(self) -> String {
        let reason = if self.0 & 1 == 1 {
            "NTFS dirty bit is set; check the volume in Windows."
        } else {
            "NTFS dirty bit is not set."
        };
        format!(
            "{reason} Primary and backup boot geometry and the two volume flag copies agree. Volume flags: 0x{:04x}. Windows hibernation and write safety were not checked. Nothing was mounted or repaired.",
            self.0
        )
    }
}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Unable to verify NTFS volume flags. Metadata is damaged, ambiguous, or uses an unsupported layout.",
    )
}

fn array<const N: usize>(buf: &[u8], at: usize) -> io::Result<[u8; N]> {
    buf.get(at..at.checked_add(N).ok_or_else(unsupported)?)
        .and_then(|x| x.try_into().ok())
        .ok_or_else(unsupported)
}

#[derive(Debug, PartialEq, Eq)]
struct Boot {
    declared_bytes: u64,
    cluster: u64,
    mft: u64,
    mirror: u64,
    record: usize,
    serial: u64,
}

fn boot(buf: &[u8], capacity: u64) -> io::Result<Boot> {
    if array::<8>(buf, 3)? != *b"NTFS    "
        || array::<2>(buf, 510)? != [0x55, 0xaa]
        || u16::from_le_bytes(array(buf, 11)?) != 512
    {
        return Err(unsupported());
    }
    let sectors = u64::from(array::<1>(buf, 13)?[0]);
    if !sectors.is_power_of_two() || sectors > 128 {
        return Err(unsupported());
    }
    let cluster = sectors * 512;
    let code = i8::from_ne_bytes(array(buf, 64)?);
    let record = match code {
        1..=127 => cluster.checked_mul(u64::try_from(code).map_err(io::Error::other)?),
        -16..=-9 => 1u64.checked_shl(u32::from(code.unsigned_abs())),
        _ => None,
    }
    .filter(|n| n.is_power_of_two() && (512..=65536).contains(n))
    .ok_or_else(unsupported)?;
    let total = u64::from_le_bytes(array(buf, 40)?)
        .checked_mul(512)
        .filter(|n| *n <= capacity)
        .ok_or_else(unsupported)?;
    // The NTFS mirror contains at least the first four records, including
    // $Volume (#3). Fail closed if a fragmented/nonstandard primary layout
    // does not give the same, independently validated record in both copies.
    let position = |at| -> io::Result<u64> {
        u64::from_le_bytes(array(buf, at)?)
            .checked_mul(cluster)
            .filter(|base| *base >= 512)
            .and_then(|base| base.checked_add(3 * record))
            .filter(|start| start.checked_add(record).is_some_and(|end| end <= total))
            .ok_or_else(unsupported)
    };
    let mft = position(48)?;
    let mirror = position(56)?;
    if mft.abs_diff(mirror) < 4 * record {
        return Err(unsupported());
    }
    Ok(Boot {
        declared_bytes: total,
        cluster,
        mft,
        mirror,
        record: record as usize,
        serial: u64::from_le_bytes(array(buf, 72)?),
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BootEvidence {
    pub primary: [u8; 512],
    pub backup: [u8; 512],
    pub status: &'static str,
}

/// Read only the two partition-boundary sectors. Never search for alternate
/// boot records, inspect files, infer repair safety, or modify a descriptor.
pub(crate) fn boot_evidence(file: &File, capacity: u64, uuid: &str) -> io::Result<BootEvidence> {
    let last = capacity
        .checked_sub(512)
        .filter(|n| *n >= 512 && *n % 512 == 0)
        .ok_or_else(unsupported)?;
    let mut primary = [0; 512];
    let mut backup = [0; 512];
    file.read_exact_at(&mut primary, 0)?;
    file.read_exact_at(&mut backup, last)?;
    let first = boot(&primary, capacity).ok();
    let second = boot(&backup, capacity).ok();
    let matches_volume = |b: &Boot| {
        b.declared_bytes == last && b.serial != 0 && format!("{:016X}", b.serial) == uuid
    };
    let zeroed = |candidate: &[u8; 512], intact: &[u8; 512]| {
        candidate.iter().all(|b| *b == 0)
            || (candidate[..510] == intact[..510] && candidate[510..] == [0, 0])
    };
    let status = match (&first, &second) {
        (Some(p), Some(b)) if p == b && matches_volume(p) => "matching-geometry",
        (Some(p), None) if matches_volume(p) && zeroed(&backup, &primary) => "zeroed-backup",
        (None, Some(b)) if matches_volume(b) && zeroed(&primary, &backup) => "zeroed-primary",
        _ => {
            return Err(io::Error::other(
                "No unambiguous NTFS boot-sector evidence for this UUID and partition boundary.",
            ));
        }
    };
    Ok(BootEvidence {
        primary,
        backup,
        status,
    })
}

fn volume(mut buf: Vec<u8>) -> io::Result<Flags> {
    let size = buf.len();
    if array::<4>(&buf, 0)? != *b"FILE" {
        return Err(unsupported());
    }
    let usa = usize::from(u16::from_le_bytes(array(&buf, 4)?));
    let count = usize::from(u16::from_le_bytes(array(&buf, 6)?));
    let start = usize::from(u16::from_le_bytes(array(&buf, 20)?));
    let used = u32::from_le_bytes(array(&buf, 24)?) as usize;
    if size < 512
        || size % 512 != 0
        || usa < 48
        || count != size / 512 + 1
        || usa + count * 2 > start.min(510)
        || start % 8 != 0
        || used > size
        || start + 4 > used
        || u32::from_le_bytes(array(&buf, 28)?) as usize != size
        || u16::from_le_bytes(array(&buf, 22)?) != 1
        || u64::from_le_bytes(array(&buf, 32)?) != 0
        || u32::from_le_bytes(array(&buf, 44)?) != 3
    {
        return Err(unsupported());
    }
    let sequence = array::<2>(&buf, usa)?;
    for i in 1..count {
        let end = i * 512 - 2;
        if array::<2>(&buf, end)? != sequence {
            return Err(unsupported());
        }
        let original = array::<2>(&buf, usa + i * 2)?;
        buf[end..end + 2].copy_from_slice(&original);
    }

    let mut pos = start;
    let mut flags = None;
    let mut own_name = false;
    let record = &buf[..used];
    loop {
        let kind = u32::from_le_bytes(array(record, pos)?);
        if kind == u32::MAX {
            return flags.filter(|_| own_name).ok_or_else(unsupported);
        }
        let len = u32::from_le_bytes(array(record, pos + 4)?) as usize;
        if len < 24 || len % 8 != 0 || kind == 0x20 {
            return Err(unsupported());
        }
        let end = pos.checked_add(len).ok_or_else(unsupported)?;
        let attr = record.get(pos..end).ok_or_else(unsupported)?;
        if matches!(kind, 0x30 | 0x70) {
            if attr[8] != 0 || attr[9] != 0 || u16::from_le_bytes(array(attr, 12)?) != 0 {
                return Err(unsupported());
            }
            let n = u32::from_le_bytes(array(attr, 16)?) as usize;
            let offset = usize::from(u16::from_le_bytes(array(attr, 20)?));
            let data = attr
                .get(offset..offset.checked_add(n).ok_or_else(unsupported)?)
                .filter(|_| offset >= 24)
                .ok_or_else(unsupported)?;
            if kind == 0x30 {
                let name = b"$\x00V\x00o\x00l\x00u\x00m\x00e\x00";
                if data.get(64) == Some(&7) && data.get(66..80) == Some(name) {
                    own_name = true;
                }
            } else {
                if data.len() != 12 || data[8..10] != [3, 1] || flags.is_some() {
                    return Err(unsupported());
                }
                flags = Some(Flags(u16::from_le_bytes(array(data, 10)?)));
            }
        }
        pos = end;
    }
}

pub(crate) fn inspect(file: &File, capacity: u64, uuid: &str) -> io::Result<Flags> {
    let mut b = [0; 512];
    file.read_exact_at(&mut b, 0)?;
    let header = boot(&b, capacity)?;
    if header.serial == 0 || format!("{:016X}", header.serial) != uuid {
        return Err(io::Error::other(
            "The on-disk NTFS serial does not match the selected UUID.",
        ));
    }
    // NTFS 3.1 normally stores the redundant boot record in the sector
    // excluded from the NTFS count, at the very end of the partition.
    // Never guess at a resized partition or look through unallocated space.
    // Reference: Tuxera NTFS-3G include/ntfs-3g/layout.h, NTFS_BOOT_SECTOR.
    if header.declared_bytes.checked_add(512) != Some(capacity) {
        return Err(io::Error::other(
            "NTFS size does not locate the backup boot sector at the partition boundary. Nothing was repaired.",
        ));
    }
    let mut alternate = [0; 512];
    file.read_exact_at(&mut alternate, header.declared_bytes)?;
    if boot(&alternate, capacity).ok().as_ref() != Some(&header) {
        return Err(io::Error::other(
            "Primary and backup NTFS boot geometry disagree or the backup is unreadable. Nothing was repaired.",
        ));
    }
    flags_from_layout(file, &header)
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum BootTrailer {
    Primary,
    Backup,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum BootDamage {
    Trailer,
    Sector,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BootPatch {
    pub offset: u64,
    pub bytes: Vec<u8>,
}

/// Never infer geometry from damaged bytes or scan for a candidate backup.
/// A sector repair requires all 512 selected bytes to have been zeroed; a
/// trailer repair independently requires an exact match outside the trailer.
pub(crate) fn zeroed_boot_patch(
    file: &File,
    capacity: u64,
    uuid: &str,
    selected: BootTrailer,
    damage: BootDamage,
) -> io::Result<BootPatch> {
    let backup_at = capacity
        .checked_sub(512)
        .filter(|n| *n >= 512)
        .ok_or_else(unsupported)?;
    let mut primary = [0; 512];
    file.read_exact_at(&mut primary, 0)?;
    let mut redundant = [0; 512];
    file.read_exact_at(&mut redundant, backup_at)?;
    let (damaged, intact, start) = match selected {
        BootTrailer::Primary => (&primary, &redundant, 0),
        BootTrailer::Backup => (&redundant, &primary, backup_at),
    };
    let header = boot(intact, capacity)?;
    let relative = match damage {
        BootDamage::Trailer if damaged[..510] == intact[..510] => 510,
        BootDamage::Sector => 0,
        _ => return Err(unsupported()),
    };
    if header.declared_bytes != backup_at
        || header.serial == 0
        || format!("{:016X}", header.serial) != uuid
        || damaged[relative..].iter().any(|&byte| byte != 0)
        || flags_from_layout(file, &header)? != Flags(0)
    {
        return Err(io::Error::other(
            "Repair requires exact zero-fill damage, an intact counterpart at the partition boundary, matching NTFS UUID, and two clean matching volume records.",
        ));
    }
    Ok(BootPatch {
        offset: start + relative as u64,
        bytes: intact[relative..].to_vec(),
    })
}

fn flags_from_layout(file: &File, header: &Boot) -> io::Result<Flags> {
    let mut b = vec![0; header.record];
    file.read_exact_at(&mut b, header.mft)?;
    let primary = volume(b)?;
    let mut b = vec![0; header.record];
    file.read_exact_at(&mut b, header.mirror)?;
    let mirror = volume(b)?;
    if primary != mirror {
        return Err(io::Error::other(
            "Primary and mirror NTFS volume flags disagree. No state could be confirmed.",
        ));
    }
    Ok(primary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::{Command, Stdio};

    // Offset locator for a mkntfs-created fixture only. Production code above
    // independently validates record identity, fixups and bounded attributes.
    fn flag_offset(image: &File, at: u64, len: usize) -> u64 {
        let mut record = vec![0; len];
        image.read_exact_at(&mut record, at).unwrap();
        let mut pos = usize::from(u16::from_le_bytes(array(&record, 20).unwrap()));
        while u32::from_le_bytes(array(&record, pos).unwrap()) != 0x70 {
            let n = u32::from_le_bytes(array(&record, pos + 4).unwrap()) as usize;
            assert!(n >= 24 && pos + n < record.len());
            pos += n;
        }
        let inner = pos + usize::from(u16::from_le_bytes(array(&record, pos + 20).unwrap())) + 10;
        assert!(inner + 2 < len && inner % 512 < 510);
        at + inner as u64
    }

    #[test]
    fn rejected_boot_has_no_out_of_bounds_reader() {
        assert!(boot(&[0; 511], 512).is_err());
        assert!(volume(vec![0; 1024]).is_err());
        let mut data = [0xff; 512];
        data[3..11].copy_from_slice(b"NTFS    ");
        data[11..13].copy_from_slice(&512u16.to_le_bytes());
        data[13] = 8;
        data[64] = 0xf6;
        data[510..].copy_from_slice(&[0x55, 0xaa]);
        assert!(boot(&data, u64::MAX).is_err());
    }

    #[test]
    #[ignore = "requires mkntfs and modifies only a newly created disposable regular image"]
    fn real_ntfs_image_dirty_bit_mirror_and_read_only_descriptor() {
        let tmp = tempfile::tempdir().unwrap();
        let image = tmp.path().join("new-test-only.img");
        let creator = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&image)
            .unwrap();
        let bytes = 32 * 1024 * 1024;
        creator.set_len(bytes).unwrap();
        let mkntfs = std::env::var_os("TOOLBOX_TEST_MKNTFS").unwrap_or_else(|| "mkntfs".into());
        assert!(
            Command::new(mkntfs)
                .args(["-F", "-Q", "-s", "512", "-c", "4096"])
                .arg(&image)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
        let ro = File::open(&image).unwrap();
        let mut b = [0; 512];
        ro.read_exact_at(&mut b, 0).unwrap();
        let h = boot(&b, bytes).unwrap();
        let uuid = format!("{:016X}", h.serial);
        let original = inspect(&ro, bytes, &uuid).unwrap();
        assert_eq!(original.0 & 1, 0);
        assert!(inspect(&ro, bytes, "0102030405060708").is_err());
        assert!(inspect(&ro, 1024, &uuid).is_err());
        let mut backup = [0; 512];
        ro.read_exact_at(&mut backup, h.declared_bytes).unwrap();
        assert_eq!(boot(&backup, bytes).unwrap(), h);
        for changed_field in [13, 72, 510] {
            let mut different = backup;
            different[changed_field] ^= 1;
            creator.write_all_at(&different, h.declared_bytes).unwrap();
            assert!(
                inspect(&ro, bytes, &uuid)
                    .unwrap_err()
                    .to_string()
                    .contains("backup")
            );
            let mut after = [0; 512];
            ro.read_exact_at(&mut after, h.declared_bytes).unwrap();
            assert_eq!(after, different, "the inspection must not fix anything");
            creator.write_all_at(&backup, h.declared_bytes).unwrap();
        }
        assert!(
            inspect(&ro, bytes + 512, &uuid)
                .unwrap_err()
                .to_string()
                .contains("boundary")
        );
        assert_eq!(inspect(&ro, bytes, &uuid).unwrap(), original);
        eprintln!(
            "Primary and backup NTFS boot geometry verified; damaged backup and shifted boundary rejected without repair."
        );
        let m = flag_offset(&ro, h.mft, h.record);
        let n = flag_offset(&ro, h.mirror, h.record);
        let changed = (original.0 | 1).to_le_bytes();
        // The surviving boot copy alone must not authorize reconstruction
        // when either independently validated volume record is dirty.
        creator.write_all_at(&[0; 512], 0).unwrap();
        let plan =
            || zeroed_boot_patch(&ro, bytes, &uuid, BootTrailer::Primary, BootDamage::Sector);
        let replacement = plan().unwrap();
        assert_eq!(replacement.offset, 0);
        assert_eq!(replacement.bytes, backup);
        creator.write_all_at(&changed, m).unwrap();
        assert!(plan().is_err());
        creator.write_all_at(&changed, n).unwrap();
        assert!(plan().is_err());
        creator.write_all_at(&original.0.to_le_bytes(), m).unwrap();
        creator.write_all_at(&original.0.to_le_bytes(), n).unwrap();
        creator.write_all_at(&b, 0).unwrap();
        eprintln!(
            "Real zeroed NTFS boot sector recovery rejected dirty and asymmetric volume records."
        );
        creator.write_all_at(&changed, m).unwrap();
        assert!(
            inspect(&ro, bytes, &uuid)
                .unwrap_err()
                .to_string()
                .contains("disagree")
        );
        creator.write_all_at(&changed, n).unwrap();
        assert_eq!(inspect(&ro, bytes, &uuid).unwrap().0 & 1, 1);
        let mut broken = [0; 1];
        ro.read_exact_at(&mut broken, h.mft + 510).unwrap();
        broken[0] ^= 1;
        creator.write_all_at(&broken, h.mft + 510).unwrap();
        assert!(inspect(&ro, bytes, &uuid).is_err());
    }
}
