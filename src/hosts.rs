//! Draft a scoped Steam hosts cleanup without changing /etc/hosts or resolver caches.
use crate::ntfs;
use sha2::{Digest, Sha512};
use std::{
    fs, io,
    net::IpAddr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub(crate) const CAP: u64 = 256 * 1024;
const DOMAINS: &[&str] = &[
    "steamcommunity.com",
    "steamstatic.com",
    "steamcontent.com",
    "steamusercontent.com",
    "api.steampowered.com",
    "store.steampowered.com",
    "s.team",
    "steamcdn-a.akamaihd.net",
];

fn is_steam(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name);
    DOMAINS.iter().any(|known| name.eq_ignore_ascii_case(known))
}

fn cleanup(text: &str) -> (String, usize) {
    let mut result = String::with_capacity(text.len());
    let mut count = 0;
    for line in text.split_inclusive('\n') {
        let (plain, newline) = line
            .strip_suffix("\r\n")
            .map(|s| (s, "\r\n"))
            .or_else(|| line.strip_suffix('\n').map(|s| (s, "\n")))
            .unwrap_or((line, ""));
        let (before, comment) = match plain.find('#') {
            Some(index) => plain.split_at(index),
            None => (plain, ""),
        };
        let tokens = token_spans(before);
        let Some(&(start, end)) = tokens.first() else {
            result.push_str(line);
            continue;
        };
        if before[start..end].parse::<IpAddr>().is_err() {
            result.push_str(line);
            continue;
        }
        let aliases = &tokens[1..];
        let removed = aliases
            .iter()
            .filter(|&&(l, r)| is_steam(&before[l..r]))
            .count();
        if removed == 0 {
            result.push_str(line);
            continue;
        }
        count += removed;
        if removed == aliases.len() {
            if !comment.is_empty() {
                result.push_str(&before[..start]);
                result.push_str(comment);
                result.push_str(newline);
            }
            continue;
        }
        let mut saved = 0;
        let mut prev = end;
        result.push_str(&before[..end]);
        for &(l, r) in aliases {
            if !is_steam(&before[l..r]) {
                result.push_str(&before[prev..r]);
                saved += 1;
            }
            prev = r;
        }
        debug_assert!(saved != 0);
        result.push_str(&before[prev..]);
        result.push_str(comment);
        result.push_str(newline);
    }
    (result, count)
}

fn token_spans(s: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (i, c) in s.char_indices() {
        if c.is_ascii_whitespace() {
            if let Some(from) = start.take() {
                spans.push((from, i));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(from) = start {
        spans.push((from, s.len()));
    }
    spans
}

pub fn describe(en: bool) -> String {
    if en {
        "Export a private original and proposal removing only the exact Steam aliases listed by the legacy tool. Preserve localhost, unrelated aliases and comments. Does not modify /etc/hosts or flush DNS.".into()
    } else {
        "导出私有原件和清理建议，只移除旧工具指定的 Steam 域名。保留 localhost、无关别名和注释。不更改 /etc/hosts，也不清理 DNS 缓存。".into()
    }
}

pub fn export() -> io::Result<String> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(io::Error::other(
            "Run the Toolbox as the regular desktop user.",
        ));
    }
    let current = ntfs::read_plain(Path::new("/etc/hosts"), CAP)?;
    let (path, count) = export_from(&current, &ntfs::user_home()?, uid)?;
    Ok(format!(
        "{count} exact Steam aliases in proposal; original system file unchanged. {}",
        path.display()
    ))
}

pub(crate) fn checked_cleanup(bytes: &[u8]) -> io::Result<(String, usize)> {
    let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    if text.contains('\0') {
        return Err(io::Error::other("hosts contains unexpected binary data."));
    }
    Ok(cleanup(text))
}

fn export_from(bytes: &[u8], home: &Path, uid: u32) -> io::Result<(PathBuf, usize)> {
    let (proposal, count) = checked_cleanup(bytes)?;
    let root = ntfs::draft_root(home, uid)?;
    let tmp = tempfile::Builder::new()
        .prefix("hosts-steam-")
        .tempdir_in(root)?;
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700))?;
    ntfs::new_file(tmp.path(), "hosts.original", bytes)?;
    ntfs::new_file(tmp.path(), "hosts.proposed", proposal.as_bytes())?;
    let manifest = serde_json::json!({
        "original_sha512": format!("{:x}", Sha512::digest(bytes)),
        "proposal_sha512": format!("{:x}", Sha512::digest(proposal.as_bytes())),
        "removed_aliases": count,
    });
    ntfs::new_file(
        tmp.path(),
        "checks.json",
        &serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?,
    )?;
    Ok((tmp.keep(), count))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_hosts_cleanup_preserves_unrelated_aliases_localhost_and_line_endings() {
        let original = "# user settings\r\n127.0.0.1 localhost steamcommunity.com personal # note\r\n::1 STORE.STEAMPOWERED.COM.\r\n203.0.113.1 www.steamcommunity.com steamstatic.com.other\r\n203.0.113.2 steamcontent.com # old\ninvalid api.steampowered.com\n\n";
        let expected = "# user settings\r\n127.0.0.1 localhost personal # note\r\n203.0.113.1 www.steamcommunity.com steamstatic.com.other\r\n# old\ninvalid api.steampowered.com\n\n";
        assert_eq!(cleanup(original), (expected.into(), 3));
    }

    #[test]
    fn private_output_keeps_exact_original_and_proposal_hash() {
        let home = tempfile::tempdir().unwrap();
        let bytes = b"127.0.0.1 localhost\n192.0.2.1 s.team";
        let uid = unsafe { libc::geteuid() };
        let (dir, count) = export_from(bytes, home.path(), uid).unwrap();
        assert_eq!(count, 1);
        assert_eq!(fs::read(dir.join("hosts.original")).unwrap(), bytes);
        let changed = fs::read(dir.join("hosts.proposed")).unwrap();
        assert_eq!(changed, b"127.0.0.1 localhost\n");
        let metadata = fs::metadata(&dir).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o077, 0);
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("checks.json")).unwrap()).unwrap();
        assert_eq!(
            manifest["proposal_sha512"],
            format!("{:x}", Sha512::digest(changed))
        );
    }
}
