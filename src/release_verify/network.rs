//! An explicitly invoked signed update from one configured HTTPS directory.
use super::{
    MANIFEST_LIMIT, SignedRelease, invalid, managed, parse, require_upgrade,
    verify_manifest_signature,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    time::Duration,
};
use ureq::{Agent, http::Uri};

pub(super) const MANIFEST: &str = "release.manifest";
pub(super) const SIGNATURE: &str = "release.sig";

pub enum Update {
    Current,
    Preview(String),
    Activated(String),
}

pub(crate) fn base_url(url: &str) -> io::Result<&str> {
    const BAD: &str =
        "Use an explicit HTTPS directory URL ending in /, without credentials, query, or fragment.";
    let uri: Uri = url.parse().map_err(|_| invalid(BAD))?;
    let path = uri.path();
    if url.len() > 2048
        || !url.starts_with("https://")
        || !url.ends_with('/')
        || url.contains(['#', '?', '\\', '%'])
        || uri.host().is_none_or(str::is_empty)
        || uri.authority().is_none_or(|a| a.as_str().contains('@'))
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_.-~".contains(&b))
        || path.contains("//")
        || path.split('/').any(|part| matches!(part, "." | ".."))
    {
        return Err(invalid(BAD));
    }
    Ok(url)
}

fn agent(seconds: u64) -> Agent {
    Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .max_response_header_size(16 * 1024)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .user_agent("SteamOS-Toolbox")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn receive(
    agent: &Agent,
    base: &str,
    name: &str,
    limit: u64,
    output: &mut impl Write,
) -> io::Result<u64> {
    let mut response = agent
        .get(format!("{base}{name}"))
        .header("accept-encoding", "identity")
        .header("connection", "close")
        .call()
        .map_err(io::Error::other)?;
    if response.status() != 200 {
        return Err(invalid(
            "Update feed did not return a complete HTTPS response (200).",
        ));
    }
    let body = response.body_mut();
    if body.content_length().is_some_and(|n| n > limit) {
        return Err(invalid("Update response exceeds its size limit."));
    }
    // Do not trust Content-Length as the size bound, including for a response
    // which has been inflated by the HTTP library.
    let total = io::copy(&mut body.as_reader().take(limit + 1), output)?;
    if total > limit {
        return Err(invalid("Update response exceeds its size limit."));
    }
    Ok(total)
}

// Shared verification for the explicit installer and the startup metadata-only
// operation. Only callers of fetch with apply can ever reach archive download.
fn verified_metadata(
    url: &str,
    key: &str,
    directory: &Path,
    agent: &Agent,
) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let base = base_url(url)?;
    let baseline = managed::status(directory, key)?.active;
    let mut bytes = Vec::new();
    let mut signature = Vec::new();
    receive(agent, base, MANIFEST, MANIFEST_LIMIT, &mut bytes)?;
    receive(agent, base, SIGNATURE, 64, &mut signature)?;
    verify_manifest_signature(&bytes, &signature, key)?;
    let advertised = parse(&bytes)?;
    if baseline.version == advertised.version {
        if baseline.manifest_sha256 != format!("{:x}", Sha256::digest(&bytes)) {
            return Err(invalid(
                "Update feed returned different signed contents for the active version.",
            ));
        }
        return Ok(None);
    }
    require_upgrade(&baseline.version, advertised.version)?;
    Ok(Some((bytes, signature)))
}

pub(crate) fn check_metadata(url: &str, key: &str, directory: &Path) -> io::Result<Option<String>> {
    verified_metadata(url, key, directory, &agent(12))?
        .map(|(bytes, _)| parse(&bytes).map(|manifest| manifest.version.to_string()))
        .transpose()
}

pub fn fetch(url: &str, key: &str, directory: &Path, apply: bool) -> io::Result<Update> {
    let base = base_url(url)?;
    let agent = agent(90);
    let Some((bytes, signature)) = verified_metadata(base, key, directory, &agent)? else {
        return Ok(Update::Current);
    };
    let advertised = parse(&bytes)?;
    if !apply {
        return Ok(Update::Preview(advertised.version.into()));
    }

    let scratch = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let archive = scratch.path().join(advertised.name);
    let manifest = scratch.path().join(MANIFEST);
    let sig = scratch.path().join(SIGNATURE);
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&archive)?;
    if receive(&agent, base, advertised.name, advertised.bytes, &mut output)? != advertised.bytes {
        return Err(invalid(
            "Downloaded archive length does not match its signed manifest.",
        ));
    }
    drop(output);
    fs::write(&manifest, &bytes)?;
    fs::write(&sig, &signature)?;
    // install() authenticates the exact download and rechecks the baseline
    // under its exclusive lock. It cannot publish an incomplete transaction.
    let verified = managed::install(
        directory,
        SignedRelease {
            archive: &archive,
            manifest: &manifest,
            signature: &sig,
        },
        key,
        false,
        true,
    )?;
    Ok(Update::Activated(verified.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_update_requires_one_unambiguous_https_directory() {
        for address in [
            "https://releases.example/",
            "https://updates.example/toolbox/v1/",
            "https://127.0.0.1:8443/releases/",
        ] {
            assert_eq!(base_url(address).unwrap(), address);
        }
        for bad in [
            "https://example.org",
            "http://localhost/",
            "//example.org/",
            "https://user@example.org/",
            "https://example.org//feed/",
            "https://example.org/a/../",
            "https://example.org/%2e/",
            "https://example.org/?query=/",
            "https://example.org/#fragment/",
            r"https://example.org/feed\/",
        ] {
            assert!(base_url(bad).is_err(), "{bad}");
        }
    }
}
