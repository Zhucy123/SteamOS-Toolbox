//! Full-tree replacement on a secondary ESP, not the current boot partition.
//! VFAT has no assumed directory exchange. Both trees and the private receipt
//! survive the two no-replace renames, with conservative recovery on interruption.
use super::*;

const TREE_RECEIPT: &str = "clover-tree-v1.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: String,
    identity: Identity,
    stable: firmware::StableEsp,
    before: String,
    after: String,
    // Older v1 receipts intentionally cannot opt into cross-mount recovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outside_sha512: Option<String>,
}

pub(super) fn secondary_only(esp: &File) -> io::Result<()> {
    let stable = firmware::stable_esp(esp)?;
    independent_boot(&firmware::inspect()?, &stable.partition)
}

fn independent_boot(inv: &firmware::Inventory, target: &str) -> io::Result<()> {
    let other = inv
        .current
        .and_then(|id| inv.ordered.iter().find(|entry| entry.id == id))
        .and_then(|entry| entry.option.as_ref())
        .is_some_and(|option| {
            option.active
                && option.loader == firmware::Loader::SteamOs
                && option
                    .partition_id
                    .as_deref()
                    .is_some_and(|p| !p.eq_ignore_ascii_case(target))
        });
    if !other || inv.next.is_some() || inv.ordered.first().map(|e| e.id) != inv.current {
        return Err(io::Error::other(
            "Use a secondary ESP only, while booted via a verified SteamOS entry on another GPT partition and with that entry first in BootOrder and no pending BootNext.",
        ));
    }
    Ok(())
}

fn official_tree(tree: &File) -> io::Result<String> {
    let loader = snapshot::bounded(tree, LOADER.as_ref(), LOADER_CAP)?;
    if !release::official_loader(&loader) && !release::previous_official_loader(&loader) {
        return Err(io::Error::other(
            "An exact supported official Clover loader is required in both trees.",
        ));
    }
    snapshot::clover_digest(tree)
}

fn confirm(efi: &File, record: &Record) -> io::Result<()> {
    let mount = &record.identity.mount;
    let esp = snapshot::esp_root(mount)?;
    if identity(mount, &esp)? != record.identity
        || firmware::stable_esp(&esp)? != record.stable
        || !same_efi(mount, efi)?
    {
        return Err(invalid());
    }
    Ok(())
}

fn known_tree(efi: &File, name: &str, digest: &str) -> io::Result<()> {
    if official_tree(&snapshot::named_dir(efi, name)?)? == digest {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn parked_name(id: &str) -> String {
    format!(".{id}-previous")
}
fn moved_name(id: &str) -> String {
    format!(".{id}-replacement")
}

pub(super) fn replace(
    esp: &File,
    efi: &File,
    root: &Path,
    uid: u32,
    source: &str,
    baseline: &str,
    binding: Identity,
    check_current_boot: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    let before = official_tree(&snapshot::named_dir(efi, "CLOVER")?)?;
    let stable = firmware::stable_esp(esp)?;
    snapshot::esp_verify(&binding.mount, &root.join(baseline), uid)?;
    let outside = snapshot::esp_outside_digest(esp, &["EFI/CLOVER"])?;
    snapshot::esp_verify(&binding.mount, &root.join(baseline), uid)?;
    let tmp = tempfile::Builder::new()
        .prefix(".clover-tree-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let id = tmp
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix('.'))
        .ok_or_else(invalid)?
        .to_owned();
    let base = snapshot::fd_path(efi);
    let work = tempfile::Builder::new()
        .prefix(".toolbox-clover-tree-stage-")
        .tempdir_in(&base)?;
    let pinned = source
        .starts_with(super::super::vendor_tree::CANDIDATE_PREFIX)
        .then_some(super::super::vendor_tree::CANDIDATE_DIGEST);
    let after = snapshot::stage_pinned_clover(&root.join(source), work.path(), uid, pinned)?;
    if after != official_tree(&snapshot::open_dir(work.path())?)? || before == after {
        return Err(io::Error::other(
            "The replacement is identical or failed complete directory verification.",
        ));
    }
    let record = Record {
        id,
        identity: binding,
        stable,
        before,
        after,
        outside_sha512: Some(outside),
    };
    let data = serde_json::to_vec(&record).map_err(io::Error::other)?;
    file(tmp.path(), TREE_RECEIPT, &data)?;
    snapshot::open_dir(tmp.path())?.sync_all()?;
    let note = snapshot::publish(tmp, root)?;
    confirm(efi, &record)?;
    known_tree(efi, "CLOVER", &record.before)?;
    let active = base.join("CLOVER");
    let previous = parked_name(&record.id);
    let parked = base.join(&previous);
    let new_content = || known_tree(efi, "CLOVER", &record.after);
    let recovery_message = |error| {
        io::Error::other(format!(
            "Whole-directory change stopped: {error}. Do not reboot until checked. Recovery record: {}",
            note.display()
        ))
    };
    check_current_boot()?;
    crate::safe_fs::rename_new(&active, &parked)?;
    let applied = (|| {
        efi.sync_all()?;
        known_tree(efi, &previous, &record.before)?;
        confirm(efi, &record)?;
        crate::safe_fs::rename_new(work.path(), &active)?;
        new_content()?;
        efi.sync_all()
    })();
    if let Err(error) = applied {
        // Automatic return only if the active name is missing and the old
        // content is still verified. Never exchange over foreign data.
        if fs::symlink_metadata(&active).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            && known_tree(efi, &previous, &record.before).is_ok()
            && crate::safe_fs::rename_new(&parked, &active).is_ok()
        {
            let _ = efi.sync_all();
        }
        return Err(recovery_message(error));
    }
    Ok(note)
}

fn read_record(note: &Path, uid: u32) -> io::Result<Record> {
    private(note, uid, 0o077)?;
    let handle = snapshot::open_dir(note)?;
    let bytes = snapshot::bounded(&handle, TREE_RECEIPT.as_ref(), 8192)?;
    let record: Record = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    let id = local_id(&record.id, "clover-tree-").map_err(io::Error::other)?;
    if note.file_name().and_then(|n| n.to_str()) != Some(&id) || record.before == record.after {
        return Err(invalid());
    }
    Ok(record)
}

pub(super) fn rollback(efi: &File, note: &Path, uid: u32, now: Identity) -> io::Result<PathBuf> {
    let record = read_record(note, uid)?;
    if now != record.identity {
        return Err(invalid());
    }
    rollback_tree(efi, note, &record, false, || confirm(efi, &record))
}

pub(super) fn recover(
    esp: &File,
    efi: &File,
    note: &Path,
    uid: u32,
    now: Identity,
    check_current_boot: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    let record = read_record(note, uid)?;
    let previous = format!("EFI/{}", parked_name(&record.id));
    let replacement = format!("EFI/{}", moved_name(&record.id));
    let Some(outside) = &record.outside_sha512 else {
        return Err(io::Error::other(
            "This older record only supports rollback in the original boot and mount.",
        ));
    };
    let check = || {
        let fresh = snapshot::esp_root(&now.mount)?;
        if identity(&now.mount, &fresh)? != now
            || !same_efi(&now.mount, efi)?
            || firmware::stable_esp(&fresh)? != record.stable
            || firmware::stable_esp(esp)? != record.stable
            || snapshot::esp_outside_digest(&fresh, &["EFI/CLOVER", &previous, &replacement])?
                != *outside
        {
            return Err(io::Error::other(
                "The EFI partition identity or unrelated EFI contents do not match the recovery record.",
            ));
        }
        check_current_boot()
    };
    rollback_tree(efi, note, &record, true, check)
}

fn rollback_tree(
    efi: &File,
    note: &Path,
    record: &Record,
    require_held_if_missing: bool,
    check: impl Fn() -> io::Result<()>,
) -> io::Result<PathBuf> {
    check()?;
    let id = &record.id;
    let base = snapshot::fd_path(efi);
    let active = base.join("CLOVER");
    let previous = parked_name(id);
    let replaced = moved_name(id);
    known_tree(efi, &previous, &record.before)?;
    match fs::symlink_metadata(&active) {
        Ok(m) if m.is_dir() => {
            known_tree(efi, "CLOVER", &record.after)?;
            check()?;
            crate::safe_fs::rename_new(&active, &base.join(&replaced))?;
            efi.sync_all()?;
            known_tree(efi, &replaced, &record.after)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Interrupted after either parking action. If there is a held
            // replacement, still verify it rather than ignoring a conflict.
            match fs::symlink_metadata(base.join(&replaced)) {
                Ok(_) => known_tree(efi, &replaced, &record.after)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound && !require_held_if_missing => {}
                Err(e) => return Err(e),
            }
        }
        _ => return Err(invalid()),
    }
    check()?;
    known_tree(efi, &previous, &record.before)?;
    crate::safe_fs::rename_new(&base.join(previous), &active)?;
    known_tree(efi, "CLOVER", &record.before)?;
    efi.sync_all()?;
    Ok(note.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_different_current_steamos_entry_is_safe_for_the_target() {
        let mut state = firmware::Inventory {
            current: Some(1),
            next: None,
            ordered: vec![firmware::Entry {
                id: 1,
                option: Some(firmware::OptionInfo {
                    active: true,
                    loader: firmware::Loader::SteamOs,
                    partition_id: Some("other".into()),
                }),
            }],
        };
        assert!(independent_boot(&state, "target").is_ok());
        assert!(independent_boot(&state, "OTHER").is_err());
        state.next = Some(2);
        assert!(independent_boot(&state, "target").is_err());
        state.next = None;
        state.current = None;
        assert!(independent_boot(&state, "target").is_err());
    }
}

// Primary ESP operations use a separate receipt and require kernel-supported
// exchange. The live directory is never parked first, even for rollback.
fn direct_boot(inv: &firmware::Inventory, partition: &str) -> io::Result<()> {
    let first = inv.ordered.first().ok_or_else(invalid)?;
    if inv.next.is_some()
        || inv.current != Some(first.id)
        || !first.option.as_ref().is_some_and(|opt| {
            opt.active
                && opt.loader == firmware::Loader::SteamOs
                && opt
                    .partition_id
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(partition))
        })
    {
        return Err(io::Error::other(
            "Boot directly from the first native SteamOS entry on the selected GPT partition, with no BootNext pending.",
        ));
    }
    Ok(())
}

pub(super) fn primary_guard(
    esp: &File,
    efi: &File,
    now: &Identity,
    partition: &str,
) -> io::Result<firmware::StableEsp> {
    secure_boot_off()?;
    let fresh = snapshot::esp_root(&now.mount)?;
    let stable = firmware::stable_esp(&fresh)?;
    if identity(&now.mount, &fresh)? != *now
        || !same_efi(&now.mount, efi)?
        || stable.partition != partition
        || firmware::stable_esp(esp)? != stable
    {
        return Err(invalid());
    }
    let native = snapshot::named_dir(efi, "steamos")?;
    let bytes = snapshot::bounded(&native, "steam.efi".as_ref(), 16 * 1024 * 1024)?;
    if !release::pe(&bytes)
        || release::official_loader(&bytes)
        || release::previous_official_loader(&bytes)
    {
        return Err(invalid());
    }
    direct_boot(&firmware::inspect()?, partition)?;
    Ok(stable)
}

fn exchange_primary(
    esp: &File,
    efi: &File,
    record: &Record,
    rollback: bool,
    guard: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    let held = parked_name(&record.id);
    let outside = || -> io::Result<()> {
        let digest = snapshot::esp_outside_digest(esp, &["EFI/CLOVER", &format!("EFI/{held}")])?;
        if record.outside_sha512.as_ref() != Some(&digest) {
            return Err(invalid());
        }
        Ok(())
    };
    let verify = |installed: bool| -> io::Result<()> {
        let (old, new) = if installed {
            (held.as_str(), "CLOVER")
        } else {
            ("CLOVER", held.as_str())
        };
        known_tree(efi, old, &record.before)?;
        known_tree(efi, new, &record.after)?;
        if snapshot::vendor_digest(&snapshot::named_dir(efi, new)?)?
            != super::super::vendor_tree::CANDIDATE_DIGEST
        {
            return Err(invalid());
        }
        outside()
    };
    verify(rollback)?;
    guard()?;
    let base = snapshot::fd_path(efi);
    crate::safe_fs::rename_exchange(&base.join("CLOVER"), &base.join(&held))?;
    efi.sync_all()?;
    verify(!rollback)
}

pub(super) fn primary(
    esp: &File,
    efi: &File,
    root: &Path,
    uid: u32,
    now: Identity,
    partition: &str,
    selection: &PrimarySelection,
) -> io::Result<PathBuf> {
    let stable = primary_guard(esp, efi, &now, partition)?;
    let (record, note, rollback) = match selection {
        PrimarySelection::Reinstall { source, baseline } => {
            let before = official_tree(&snapshot::named_dir(efi, "CLOVER")?)?;
            snapshot::esp_verify(&now.mount, &root.join(baseline), uid)?;
            let outside = snapshot::esp_outside_digest(esp, &["EFI/CLOVER"])?;
            snapshot::esp_verify(&now.mount, &root.join(baseline), uid)?;
            let tmp = tempfile::Builder::new()
                .prefix(".clover-primary-")
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in(root)?;
            let id = tmp
                .path()
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|v| v.strip_prefix('.'))
                .ok_or_else(invalid)?
                .to_owned();
            let base = snapshot::fd_path(efi);
            let staged = tempfile::Builder::new()
                .prefix(".toolbox-primary-")
                .tempdir_in(&base)?;
            let after = snapshot::stage_pinned_clover(
                &root.join(source),
                staged.path(),
                uid,
                Some(super::super::vendor_tree::CANDIDATE_DIGEST),
            )?;
            if before == after {
                return Err(io::Error::other("Clover already matches the candidate."));
            }
            let record = Record {
                id,
                identity: now.clone(),
                stable,
                before,
                after,
                outside_sha512: Some(outside),
            };
            file(
                tmp.path(),
                TREE_RECEIPT,
                &serde_json::to_vec(&record).map_err(io::Error::other)?,
            )?;
            snapshot::open_dir(tmp.path())?.sync_all()?;
            let note = snapshot::publish(tmp, root)?;
            crate::safe_fs::rename_new(staged.path(), &base.join(parked_name(&record.id)))?;
            let _ = staged.keep();
            efi.sync_all()?;
            (record, note, false)
        }
        PrimarySelection::Rollback { receipt } => {
            let note = root.join(receipt);
            private(&note, uid, 0o077)?;
            let raw = snapshot::bounded(&snapshot::open_dir(&note)?, TREE_RECEIPT.as_ref(), 8192)?;
            let record: Record = serde_json::from_slice(&raw).map_err(io::Error::other)?;
            if record.id != *receipt || record.stable != stable || record.before == record.after {
                return Err(invalid());
            }
            (record, note, true)
        }
    };
    exchange_primary(esp, efi, &record, rollback, || {
        if primary_guard(esp, efi, &now, partition)? != record.stable {
            return Err(invalid());
        }
        Ok(())
    })
    .map_err(|e| {
        io::Error::other(format!(
            "Primary Clover exchange could not be confirmed: {e}. Inspect both trees and {} before reboot. No fallback rename attempted.",
            note.display()
        ))
    })?;
    Ok(note)
}

#[cfg(test)]
mod primary_tests {
    use super::*;
    const PART: &str = "aaaaaaaa-1111-2222-3333-444444444444";
    #[test]
    fn primary_requires_explicit_partition_vendor_backup_and_direct_boot() {
        let op = "clover-primary-reinstall";
        let input = format!("/esp|{PART}|clover-vendor-Abc123|esp-files-Def345");
        assert!(
            Operation::parse(op, &input)
                .unwrap()
                .describe(true)
                .contains("primary ESP")
        );
        for bad in [
            input.replace(PART, "disk"),
            input.replace(PART, "00000000-0000-0000-0000-000000000000"),
            input.replace("vendor-", ""),
            input.replace("/esp", "/tmp"),
            input.replace("esp-files-", "../"),
        ] {
            assert!(Operation::parse(op, &bad).is_err());
        }
        assert!(
            Operation::parse(
                "clover-primary-rollback",
                &format!("/esp|{PART}|clover-tree-Abc123")
            )
            .is_err()
        );
        let mut state = firmware::Inventory {
            current: Some(1),
            next: None,
            ordered: vec![firmware::Entry {
                id: 1,
                option: Some(firmware::OptionInfo {
                    active: true,
                    loader: firmware::Loader::SteamOs,
                    partition_id: Some(PART.to_ascii_uppercase()),
                }),
            }],
        };
        direct_boot(&state, PART).unwrap();
        assert!(direct_boot(&state, "elsewhere").is_err());
        state.next = Some(1);
        assert!(direct_boot(&state, PART).is_err());
        state.next = None;
        state.current = Some(2);
        assert!(direct_boot(&state, PART).is_err());
        state.current = Some(1);
        state.ordered[0].option.as_mut().unwrap().loader = firmware::Loader::Clover;
        assert!(direct_boot(&state, PART).is_err());
    }

    #[test]
    #[ignore = "uses only the pinned Clover ZIP in a temporary directory"]
    fn primary_exchange_offline_preserves_native_boot_and_refuses_drift() {
        let zip = PathBuf::from(std::env::var_os("TOOLBOX_CLOVER_ZIP").unwrap());
        let home = tempfile::tempdir().unwrap();
        let uid = unsafe { libc::geteuid() };
        let candidate =
            crate::clover::vendor_tree::stage(&zip, home.path(), uid, true, None).unwrap();
        let root = match std::env::var_os("TOOLBOX_PRIMARY_VFAT_FIXTURE") {
            Some(parent) => {
                snapshot::confirm_vfat(&snapshot::open_dir(Path::new(&parent)).unwrap()).unwrap();
                tempfile::tempdir_in(parent).unwrap()
            }
            None => tempfile::tempdir().unwrap(),
        };
        let base = root.path().join("EFI");
        let active = base.join("CLOVER");
        let native = base.join("steamos");
        fs::create_dir_all(&native).unwrap();
        fs::write(native.join("steam.efi"), b"unrelated marker").unwrap();
        let id = "clover-primary-Abc123";
        let held = base.join(parked_name(id));
        let esp = snapshot::open_dir(root.path()).unwrap();
        let efi = snapshot::open_dir(&base).unwrap();
        fs::create_dir(&active).unwrap();
        snapshot::stage_clover(&candidate, &active, uid).unwrap();
        fs::write(active.join("config.plist"), "old settings").unwrap();
        let before = official_tree(&snapshot::named_dir(&efi, "CLOVER").unwrap()).unwrap();
        let outside = snapshot::esp_outside_digest(&esp, &["EFI/CLOVER"]).unwrap();
        fs::create_dir(&held).unwrap();
        let after = snapshot::stage_pinned_clover(
            &candidate,
            &held,
            uid,
            Some(crate::clover::vendor_tree::CANDIDATE_DIGEST),
        )
        .unwrap();
        let record = Record {
            id: id.into(),
            identity: Identity {
                mount: root.path().into(),
                device: 1,
                mount_id: 2,
                boot: "fixture".into(),
            },
            stable: serde_json::from_value(
                serde_json::json!({"partition":PART,"fat_volume":"ABCD-1234"}),
            )
            .unwrap(),
            before,
            after,
            outside_sha512: Some(outside),
        };
        let swap = |undo| exchange_primary(&esp, &efi, &record, undo, || Ok(()));
        assert!(exchange_primary(&esp, &efi, &record, false, || Err(invalid())).is_err());
        assert_eq!(
            fs::read(active.join("config.plist")).unwrap(),
            b"old settings"
        );
        swap(false).unwrap();
        assert_eq!(
            fs::read(held.join("config.plist")).unwrap(),
            b"old settings"
        );
        assert!(swap(false).is_err());
        fs::write(native.join("steam.efi"), b"modified").unwrap();
        assert!(swap(true).is_err());
        fs::write(native.join("steam.efi"), b"unrelated marker").unwrap();
        fs::write(held.join("config.plist"), b"foreign").unwrap();
        assert!(swap(true).is_err());
        fs::write(held.join("config.plist"), b"old settings").unwrap();
        swap(true).unwrap();
        assert_eq!(
            fs::read(active.join("config.plist")).unwrap(),
            b"old settings"
        );
        assert_eq!(
            fs::read(native.join("steam.efi")).unwrap(),
            b"unrelated marker"
        );
        assert!(swap(true).is_err());
    }
}
