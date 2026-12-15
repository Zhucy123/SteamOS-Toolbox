//! The real CLI in an empty HOME and PATH. No devices, firmware, UDisks,
//! external filesystem utilities or elevated privileges are needed.
use sha2::{Digest, Sha512};
use std::{
    fs::{self, File},
    os::unix::fs::{FileExt, MetadataExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

fn run(home: &Path, op: &str, target: &str, apply: bool, success: bool) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_steamos-toolbox"));
    c.args(["--action", op, target])
        .env("HOME", home)
        .env("PATH", home);
    if apply {
        c.arg("--apply");
    }
    let out = c.output().unwrap();
    assert_eq!(out.status.success(), success, "{op} {target:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn private_output(home: &Path, prefix: &str) -> PathBuf {
    let mut items = fs::read_dir(home.join(".steamos-toolbox-drafts"))
        .unwrap()
        .map(|item| item.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(prefix)
        });
    let first = items.next().unwrap();
    assert!(items.next().is_none());
    assert_eq!(first.metadata().unwrap().mode() & 0o777, 0o700);
    first
}

const UUID: &str = "0123456789ABCDEF";

// A minimal metadata fixture, not a mountable filesystem: an intact pair of
// boundary boot records and two independent NTFS 3.1 $Volume records.
fn metadata_pair() -> Vec<u8> {
    let mut image = vec![0; 32 * 512];
    let mut sector = [0u8; 512];
    sector[3..11].copy_from_slice(b"NTFS    ");
    sector[11..13].copy_from_slice(&512_u16.to_le_bytes());
    sector[13] = 1;
    sector[40] = 31;
    sector[48] = 2;
    sector[56] = 12;
    sector[64] = 1;
    sector[72..80].copy_from_slice(&u64::from_str_radix(UUID, 16).unwrap().to_le_bytes());
    sector[510..].copy_from_slice(&[0x55, 0xaa]);
    image[..512].copy_from_slice(&sector);
    image[31 * 512..].copy_from_slice(&sector);
    let mut volume = [0u8; 512];
    volume[..4].copy_from_slice(b"FILE");
    volume[4] = 48;
    volume[6] = 2;
    volume[20] = 56;
    volume[22] = 1;
    volume[24] = 204;
    volume[28..32].copy_from_slice(&512_u32.to_le_bytes());
    volume[44] = 3;
    volume[48] = 11;
    volume[510] = 11;
    // Resident FILE_NAME and VOLUME_INFORMATION attributes.
    volume[56] = 0x30;
    volume[60] = 104;
    volume[72] = 80;
    volume[76] = 24;
    volume[144] = 7;
    volume[146..160].copy_from_slice(b"$\x00V\x00o\x00l\x00u\x00m\x00e\x00");
    volume[160] = 0x70;
    volume[164] = 40;
    volume[176] = 12;
    volume[180] = 24;
    volume[192..194].copy_from_slice(&[3, 1]);
    volume[200..204].fill(0xff);
    for sector in [5, 15] {
        image[sector * 512..(sector + 1) * 512].copy_from_slice(&volume);
    }
    image
}

#[test]
fn ntfs_copy_actions_apply_only_to_new_private_files_and_reject_drift() {
    if unsafe { libc::geteuid() } == 0 {
        return; // Production refuses root.
    }
    let pristine = metadata_pair();
    for (op, sector, length) in [
        ("ntfs-image-boot-rehearse", 0, 2),
        ("ntfs-image-backup-boot-rehearse", 31, 2),
        ("ntfs-image-zeroed-primary-rehearse", 0, 512),
        ("ntfs-image-zeroed-backup-rehearse", 31, 512),
    ] {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let input = home.join("test copy.img");
        let mut damaged = pristine.clone();
        let end = (sector + 1) * 512;
        damaged[end - length..end].fill(0);
        fs::write(&input, &damaged).unwrap();
        let target = format!("{UUID}|{}", input.display());
        let review = run(home, op, &target, false, true);
        assert!(review.contains(UUID) && review.contains(input.to_str().unwrap()));
        assert!(review.contains("Does not verify hibernation"));
        let link = home.join("link.img");
        symlink(&input, &link).unwrap();
        run(home, op, &format!("{UUID}|{}", link.display()), true, false);
        run(
            home,
            op,
            &target.replace(UUID, "FFFFFFFFFFFFFFFF"),
            true,
            false,
        );
        let mut dirty = damaged.clone();
        dirty[5 * 512 + 194] = 1;
        fs::write(&input, dirty).unwrap();
        run(home, op, &target, true, false);
        assert!(!home.join(".steamos-toolbox-drafts").exists());
        fs::write(&input, &damaged).unwrap();
        let result = run(home, op, &target, true, true);
        let published = private_output(home, "ntfs-boot-rehearsal-");
        assert!(result.contains(published.file_name().unwrap().to_str().unwrap()));
        let copy = published.join("image-copy.img");
        assert_eq!(fs::read(&input).unwrap(), damaged);
        assert_eq!(fs::read(&copy).unwrap(), pristine);
        assert_eq!(copy.metadata().unwrap().mode() & 0o777, 0o600);
        let version = if length == 2 { 1 } else { 2 };
        let receipt: serde_json::Value = serde_json::from_slice(
            &fs::read(published.join(format!("rehearsal-v{version}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(
            receipt["source_sha512"],
            format!("{:x}", Sha512::digest(&damaged))
        );
        assert_eq!(
            receipt["output_sha512"],
            format!("{:x}", Sha512::digest(&pristine))
        );
        assert_eq!(receipt["hibernation_checked"], false);
    }
}

#[test]
fn image_reviews_reject_special_paths_and_display_controls() {
    let home = tempfile::tempdir().unwrap();
    for path in [
        "relative.img",
        "/dev/zero.img",
        "/proc/self/fd/3.img",
        "/sys/dir/vol.img",
        "/tmp/../vol.img",
        "/tmp/a|b.img",
        "/tmp/a\nb.img",
        "/tmp/\u{202e}a.img",
        "/tmp/\u{2066}a.img",
    ] {
        run(home.path(), "esp-image-import", path, false, false);
        run(
            home.path(),
            "ntfs-image-boot-rehearse",
            &format!("{UUID}|{path}"),
            false,
            false,
        );
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
#[ignore = "Hashes multiple copies of a 33 MiB synthetic FAT32 geometry fixture"]
fn esp_image_import_verify_reconstruct_and_reject_modified_copy() {
    assert_ne!(unsafe { libc::geteuid() }, 0);
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let input = home.join("esp test.img");
    let f = File::create(&input).unwrap();
    let sectors = 66816u32;
    f.set_len(u64::from(sectors) * 512).unwrap();
    let mut header = [0u8; 512];
    header[11..13].copy_from_slice(&512u16.to_le_bytes());
    header[13] = 1;
    header[14] = 32;
    header[16] = 2;
    header[32..36].copy_from_slice(&sectors.to_le_bytes());
    header[36..40].copy_from_slice(&520u32.to_le_bytes());
    header[44] = 2;
    header[50] = 6;
    header[67..71].copy_from_slice(&0x12345678u32.to_le_bytes());
    header[82..90].copy_from_slice(b"FAT32   ");
    header[510..].copy_from_slice(&[0x55, 0xaa]);
    f.write_all_at(&header, 0).unwrap();
    f.write_all_at(&header, 6 * 512).unwrap();
    drop(f);
    let target = input.to_str().unwrap();
    let hash = |path: &Path| Sha512::digest(fs::read(path).unwrap());
    let original = hash(&input);
    assert!(run(home, "esp-image-import", target, false, true).contains(target));
    assert!(!home.join(".steamos-toolbox-drafts").exists());
    run(home, "esp-image-import", target, true, true);
    let backup = private_output(home, "esp-image-");
    let id = backup.file_name().unwrap().to_str().unwrap();
    for op in ["esp-image-verify", "esp-image-rehearse"] {
        assert!(run(home, op, id, false, true).contains(id));
        run(home, op, id, true, true);
    }
    let copy = private_output(home, "esp-image-rehearsal-").join("ESP.img");
    assert_eq!(hash(&copy), original);
    let stored = backup.join("ESP.img");
    fs::OpenOptions::new()
        .write(true)
        .open(stored)
        .unwrap()
        .write_all_at(&[42], 8192)
        .unwrap();
    run(home, "esp-image-rehearse", id, true, false);
    assert_eq!(
        private_output(home, "esp-image-rehearsal-").join("ESP.img"),
        copy
    );
    assert_eq!(hash(&input), original);
}
