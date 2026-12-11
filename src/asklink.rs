//! Stage one verified HTTPS-distributed AskLink package without running it.
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

const VERSION: &str = "4.4.2.6";
const URL: &str = "https://dl.asklink.com/download/linux/AskLink-4.4.2.6-x86_64.deb";
// Fixed integrity anchor measured from the publisher's HTTPS distribution,
// not a publisher signature or a trust claim covering other versions.
const DIGEST: &str = "f9988b5b0ac871b533bf551f4bc9b9278964d79576348d748aba1714c73497e3";
const LENGTH: usize = 40_402_390;
const PREFIX: &str = "opt/AskLink/";
const FILES: [(&str, u64); 5] = [
    ("opt/AskLink/AskLink", 52_276_800),
    (
        "opt/AskLink/SkinSources/Fonts/SC/Noto_Sans_SC.pack",
        13_075_653,
    ),
    ("opt/AskLink/SkinSources/Skin/Skin", 6_562_737),
    ("usr/share/applications/AskLink.desktop", 181),
    ("usr/share/icons/hicolor/scalable/apps/AskLink.svg", 909),
];

pub fn plan(en: bool) -> &'static str {
    if en {
        "Stage the pinned AskLink 4.4.2.6 x86-64 files from the publisher in a new private user directory. No package manager, administrator access, launch, autostart, or remote connection. Runtime compatibility has not been verified."
    } else {
        "从厂商下载固定版 AskLink 4.4.2.6 x86_64 文件，并暂存到新的当前用户私有目录。不使用包管理器、提权、启动、自启或远程连接。运行兼容性尚未验证。"
    }
}

pub fn stage(local: Option<&Path>) -> io::Result<String> {
    let uid = unsafe { libc::geteuid() };
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| bad("Missing HOME."))?;
    if uid == 0 || !home.is_absolute() || home.canonicalize()? != home {
        return Err(bad("Use a regular desktop user with a canonical HOME."));
    }
    checked_dir(&home, uid)?;
    let final_name = format!("asklink-{VERSION}");
    let parts = [".local", "share", "steamos-toolbox"];
    let root = home.join(parts.join("/"));
    let mut preflight = home.clone();
    for part in parts {
        preflight.push(part);
        match checked_dir(&preflight, uid) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    absent(&root.join(&final_name))?;
    let mut bytes = Vec::with_capacity(LENGTH);
    if let Some(path) = local {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != LENGTH as u64 {
            return Err(bad("Choose the exact regular AskLink 4.4.2.6 package."));
        }
        file.take(LENGTH as u64 + 1).read_to_end(&mut bytes)?;
    } else {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(150)))
            .user_agent("SteamOS-Toolbox")
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into();
        let mut response = agent.get(URL).call().map_err(io::Error::other)?;
        if response.status() != 200 {
            return Err(bad("The publisher did not return the expected package."));
        }
        response
            .body_mut()
            .as_reader()
            .take(LENGTH as u64 + 1)
            .read_to_end(&mut bytes)?;
    }
    if bytes.len() != LENGTH || format!("{:x}", Sha256::digest(&bytes)) != DIGEST {
        return Err(bad(
            "The package does not match the pinned AskLink release.",
        ));
    }
    let data = data_tar(&bytes)?;
    // Do not create user directories when the upstream package fails validation.
    let mut at = home;
    for part in parts {
        at.push(part);
        match fs::DirBuilder::new().mode(0o700).create(&at) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        checked_dir(&at, uid)?;
    }
    publish(&root, &final_name, data).map(|path| path.display().to_string())
}

fn absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "AskLink staging destination already exists.",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn bad(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn checked_dir(path: &Path, uid: u32) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
        return Err(bad(
            "The data path must use owned, non-symlink directories.",
        ));
    }
    Ok(())
}

fn data_tar(mut bytes: &[u8]) -> io::Result<&[u8]> {
    bytes = bytes
        .strip_prefix(b"!<arch>\n")
        .ok_or_else(|| bad("Invalid package header."))?;
    let mut data = None;
    for expected in ["debian-binary", "control.tar.gz", "data.tar.gz"] {
        let (header, rest) = bytes
            .split_at_checked(60)
            .ok_or_else(|| bad("Truncated package."))?;
        let name = std::str::from_utf8(&header[..16])
            .map_err(io::Error::other)?
            .trim_end();
        if name.trim_end_matches('/') != expected || &header[58..] != b"`\n" {
            return Err(bad("Unexpected package members."));
        }
        let size: usize = std::str::from_utf8(&header[48..58])
            .map_err(io::Error::other)?
            .trim()
            .parse()
            .map_err(io::Error::other)?;
        let (payload, rest) = rest
            .split_at_checked(size)
            .ok_or_else(|| bad("Truncated member."))?;
        bytes = if size % 2 == 1 {
            rest.strip_prefix(b"\n")
                .ok_or_else(|| bad("Invalid member alignment."))?
        } else {
            rest
        };
        match expected {
            "debian-binary" if payload != b"2.0\n" => return Err(bad("Unsupported DEB package.")),
            "data.tar.gz" => data = Some(payload),
            _ => (),
        }
    }
    if !bytes.is_empty() {
        return Err(bad("Unexpected extra package data."));
    }
    data.ok_or_else(|| bad("Missing DEB data archive."))
}

fn publish(root: &Path, name: &str, data: &[u8]) -> io::Result<PathBuf> {
    let dest = root.join(name);
    absent(&dest)?;
    let temp = tempfile::Builder::new()
        .prefix(".asklink-stage-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(root)?;
    let mut seen = [false; FILES.len()];
    let mut tar = tar::Archive::new(GzDecoder::new(data).take(74 * 1024 * 1024));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let raw = entry.path_bytes();
        let path = std::str::from_utf8(&raw).map_err(io::Error::other)?;
        let path = path.strip_prefix("./").unwrap_or(path);
        if entry.header().entry_type().is_dir() {
            if entry.size() != 0
                || !(path.is_empty()
                    || path == "."
                    || FILES.iter().any(|(file, _)| {
                        file.strip_prefix(path.trim_end_matches('/'))
                            .is_some_and(|tail| tail.starts_with('/'))
                    }))
            {
                return Err(bad("Unexpected bundled directory."));
            }
            continue;
        }
        let idx = FILES
            .iter()
            .position(|(item, _)| path == *item)
            .ok_or_else(|| bad("Unexpected bundled file."))?;
        if !entry.header().entry_type().is_file() || entry.size() != FILES[idx].1 || seen[idx] {
            return Err(bad("Unexpected bundled file shape."));
        }
        seen[idx] = true;
        if let Some(local) = FILES[idx].0.strip_prefix(PREFIX) {
            let target = temp.path().join(local);
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(target.parent().ok_or_else(|| bad("Invalid file parent."))?)?;
            let mut dst = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(if idx == 0 { 0o700 } else { 0o600 })
                .open(target)?;
            if io::copy(&mut entry, &mut dst)? != FILES[idx].1 {
                return Err(bad("Truncated staged file."));
            }
            dst.sync_all()?;
        }
    }
    if !seen.into_iter().all(|s| s) {
        return Err(bad("The required AskLink payload is incomplete."));
    }
    let mut receipt = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp.path().join("SOURCE.txt"))?;
    writeln!(
        receipt,
        "{URL}\nSHA-256 {DIGEST}\nStaged only. No shortcut, service, or autostart enrolled."
    )?;
    receipt.sync_all()?;
    for dir in [
        "SkinSources/Fonts/SC",
        "SkinSources/Fonts",
        "SkinSources/Skin",
        "SkinSources",
        "",
    ] {
        File::open(temp.path().join(dir))?.sync_all()?;
    }
    crate::safe_fs::rename_new(temp.path(), &dest)?;
    File::open(root)?.sync_all()?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asklink_archive_refuses_non_deb_and_incomplete_members() {
        assert!(data_tar(b"random").is_err());
        assert!(data_tar(b"!<arch>\n").is_err());
    }

    #[test]
    #[ignore = "needs an exact vendor archive; never runs it"]
    fn asklink_actual_vendor_package_stages_without_installing_or_overwriting() {
        let path = env::var_os("TOOLBOX_ASKLINK_PACKAGE").unwrap();
        let bytes = fs::read(path).unwrap();
        assert_eq!(bytes.len(), LENGTH);
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), DIGEST);
        let root = tempfile::tempdir().unwrap();
        let dest = publish(root.path(), "asklink", data_tar(&bytes).unwrap()).unwrap();
        assert_eq!(
            fs::metadata(dest.join("AskLink")).unwrap().len(),
            FILES[0].1
        );
        assert_eq!(
            fs::metadata(dest.join("SkinSources/Fonts/SC/Noto_Sans_SC.pack"))
                .unwrap()
                .len(),
            FILES[1].1
        );
        assert!(dest.join("SOURCE.txt").is_file());
        assert!(!dest.join("usr").exists());
        assert!(publish(root.path(), "asklink", data_tar(&bytes).unwrap()).is_err());
    }
}
