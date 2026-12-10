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
