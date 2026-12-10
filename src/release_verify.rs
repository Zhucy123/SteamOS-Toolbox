//! Verify a local release archive without extracting, executing or trusting
//! a key distributed with the package. No network, installer or trust store.
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

const MANIFEST_LIMIT: u64 = 512;
const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;
const DOMAIN: &str = "SteamOS Toolbox release manifest v1";
const TARGET: &str = "linux-x86_64";

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    fn nibble(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    if s.len() != N * 2 {
        return None;
    }
    let mut bytes = [0; N];
    for (dst, pair) in bytes.iter_mut().zip(s.as_bytes().chunks_exact(2)) {
        *dst = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(bytes)
}

fn decimal(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) && (s == "0" || !s.starts_with('0')))
        .then(|| s.parse().ok())
        .flatten()
}

fn version(s: &str) -> bool {
    let core = if let Some((core, beta)) = s.split_once("-beta.") {
        if decimal(beta).is_none_or(|n| n == 0) {
            return false;
        }
        core
    } else {
        s
    };
    let parts: Vec<_> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| decimal(p).is_some())
}

struct Manifest<'a> {
    version: &'a str,
    name: &'a str,
    bytes: u64,
    digest: [u8; 32],
}

fn parse(data: &[u8]) -> io::Result<Manifest<'_>> {
    const ERR: &str = "Release manifest is not in the canonical v1 format.";
    let text = std::str::from_utf8(data).map_err(|_| invalid(ERR))?;
    let mut lines = text.split('\n');
    if lines.next() != Some(DOMAIN) || lines.next() != Some("target=linux-x86_64") {
        return Err(invalid(ERR));
    }
    let mut field = |prefix: &str| {
        lines
            .next()
            .and_then(|row| row.strip_prefix(prefix))
            .ok_or_else(|| invalid(ERR))
    };
    let ver = field("version=")?;
    let name = field("archive=")?;
    let size = field("size=")?;
    let digest = hex(field("sha256=")?).ok_or_else(|| invalid(ERR))?;
    let bytes = decimal(size)
        .filter(|n| (1..=MAX_ARCHIVE).contains(n))
        .ok_or_else(|| invalid(ERR))?;
    if !version(ver)
        || name != format!("steamos-toolbox-{ver}-{TARGET}.tar.gz")
        || lines.next() != Some("")
        || lines.next().is_some()
    {
        return Err(invalid(ERR));
    }
    Ok(Manifest {
        version: ver,
        name,
        bytes,
        digest,
    })
}

fn regular(path: &Path, limit: u64) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let metadata = f.metadata()?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(invalid("Expected a size-bounded regular file."));
    }
    Ok(f)
}

fn small(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    regular(path, limit)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("Input exceeded its size limit."));
    }
    Ok(bytes)
}

#[derive(Debug)]
pub struct Verified {
    pub version: String,
    pub key_sha256: String,
}

pub fn verify(
    archive: &Path,
    manifest: &Path,
    sig: &Path,
    public_key: &str,
) -> io::Result<Verified> {
    let key = hex::<32>(public_key).ok_or_else(|| {
        invalid(
            "Pass the independently trusted 32-byte Ed25519 public key as 64 lowercase hex digits.",
        )
    })?;
    let data = small(manifest, MANIFEST_LIMIT)?;
    let signature = small(sig, 64)?;
    if signature.len() != 64
        || UnparsedPublicKey::new(&ED25519, key)
            .verify(&data, &signature)
            .is_err()
    {
        return Err(invalid(
            "Release signature does not match the supplied public key.",
        ));
    }
    let parsed = parse(&data)?;
    if archive.file_name().and_then(|name| name.to_str()) != Some(parsed.name) {
        return Err(invalid("Archive name does not match the signed manifest."));
    }
    let file = regular(archive, parsed.bytes)?;
    let mut stream = file.take(parsed.bytes + 1);
    let mut digest = Sha256::new();
    let mut count = 0;
    let mut buffer = [0_u8; 65_536];
    loop {
        let length = stream.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        count += length as u64;
        digest.update(&buffer[..length]);
    }
    if count != parsed.bytes || <[u8; 32]>::from(digest.finalize()) != parsed.digest {
        return Err(invalid(
            "Archive size or SHA-256 does not match the signed manifest.",
        ));
    }
    Ok(Verified {
        version: parsed.version.to_owned(),
        key_sha256: format!("{:x}", Sha256::digest(key)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn signature_binds_release_metadata_and_archive_exactly() {
        let root = tempfile::tempdir().unwrap();
        let name = "steamos-toolbox-0.2.0-beta.53-linux-x86_64.tar.gz";
        let archive = root.path().join(name);
        let manifest = root.path().join("manifest");
        let sig = root.path().join("signature");
        let data = b"not executable; test archive bytes";
        let signed = format!(
            "{DOMAIN}\ntarget={TARGET}\nversion=0.2.0-beta.53\narchive={name}\nsize={}\nsha256={:x}\n",
            data.len(),
            Sha256::digest(data)
        );
        let key = Ed25519KeyPair::from_seed_unchecked(&[61; 32]).unwrap();
        let public = |key: &Ed25519KeyPair| {
            key.public_key()
                .as_ref()
                .iter()
                .map(|c| format!("{c:02x}"))
                .collect::<String>()
        };
        let public_key = public(&key);
        fs::write(&archive, data).unwrap();
        fs::write(&manifest, &signed).unwrap();
        fs::write(&sig, key.sign(signed.as_bytes()).as_ref()).unwrap();
        assert_eq!(
            verify(&archive, &manifest, &sig, &public_key)
                .unwrap()
                .version,
            "0.2.0-beta.53"
        );
        assert!(
            verify(
                &archive,
                &manifest,
                &sig,
                &public(&Ed25519KeyPair::from_seed_unchecked(&[62; 32]).unwrap())
            )
            .is_err()
        );
        let other = root.path().join("alias").join(name);
        fs::create_dir(other.parent().unwrap()).unwrap();
        symlink(&archive, &other).unwrap();
        assert!(verify(&other, &manifest, &sig, &public_key).is_err());
        fs::write(
            &manifest,
            signed.replace("target=linux-x86_64", "target=linux-aarch64"),
        )
        .unwrap();
        assert!(verify(&archive, &manifest, &sig, &public_key).is_err());
        let wrong = format!("{signed}size=1\n");
        fs::write(&manifest, &wrong).unwrap();
        fs::write(&sig, key.sign(wrong.as_bytes()).as_ref()).unwrap();
        assert!(verify(&archive, &manifest, &sig, &public_key).is_err());
        fs::write(&manifest, &signed).unwrap();
        fs::write(&sig, key.sign(signed.as_bytes()).as_ref()).unwrap();
        fs::write(&archive, vec![0; data.len()]).unwrap();
        assert!(verify(&archive, &manifest, &sig, &public_key).is_err());
    }
}
