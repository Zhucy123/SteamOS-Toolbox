//! Explicit, private startup update settings. Offline and HTTPS opt-ins are separate.
use crate::release_verify::{self, SignedRelease};
use serde::Deserialize;
use std::{
    env,
    fs::OpenOptions,
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const FILE: &str = "offline-startup-update.json";
const ONLINE_FILE: &str = "https-startup-update.json";
const LIMIT: u64 = 8192;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyConfig {
    cache: PathBuf,
    selection: PathBuf,
    public_key: String,
    current_archive: PathBuf,
    current_manifest: PathBuf,
    current_signature: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedConfig {
    cache: PathBuf,
    managed_store: PathBuf,
    public_key: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Config {
    Legacy(LegacyConfig),
    Managed(ManagedConfig),
}

fn parse(data: &[u8]) -> io::Result<Config> {
    let c: Config = serde_json::from_slice(data)
        .map_err(|_| io::Error::other("Malformed startup update config; see README."))?;
    let (paths, key) = match &c {
        Config::Legacy(c) => (
            vec![
                &c.cache,
                &c.selection,
                &c.current_archive,
                &c.current_manifest,
                &c.current_signature,
            ],
            &c.public_key,
        ),
        Config::Managed(c) => (vec![&c.cache, &c.managed_store], &c.public_key),
    };
    if !paths
        .iter()
        .all(|p| p.is_absolute() && p.file_name().is_some())
        || key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(io::Error::other(
            "Use absolute paths and a separately trusted Ed25519 public key in lowercase hex.",
        ));
    }
    Ok(c)
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResultState {
    Disabled,
    UpToDateInCache,
    Available(String),
}

fn config_directory() -> Option<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    absolute("XDG_CONFIG_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".config")))
        .map(|config| config.join("steamos-toolbox"))
}

fn read_config(dir: &Path, uid: u32, name: &str) -> io::Result<Option<Vec<u8>>> {
    if uid == 0 {
        return Ok(None);
    }
    let original = match dir.canonicalize() {
        Ok(p) if p == dir => p,
        Ok(_) => {
            return Err(io::Error::other(
                "Startup update config directory must be canonical.",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let pinned = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(original)?;
    let resolved = Path::new("/proc/self/fd")
        .join(pinned.as_raw_fd().to_string())
        .join(name);
    let source = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(resolved)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let d = pinned.metadata()?;
    let f = source.metadata()?;
    if d.uid() != uid
        || d.mode() & 0o022 != 0
        || !f.is_file()
        || f.uid() != uid
        || f.mode() & 0o7777 != 0o600
        || f.nlink() != 1
        || !(1..=LIMIT).contains(&f.len())
    {
        return Err(io::Error::other(
            "Startup update config must be a single private 0600 user file.",
        ));
    }
    let mut data = Vec::new();
    (&source).take(LIMIT + 1).read_to_end(&mut data)?;
    let after = source.metadata()?;
    if data.len() as u64 != f.len()
        || after.len() != f.len()
        || (f.mtime(), f.mtime_nsec(), f.ctime(), f.ctime_nsec())
            != (
                after.mtime(),
                after.mtime_nsec(),
                after.ctime(),
                after.ctime_nsec(),
            )
    {
        return Err(io::Error::other(
            "Startup update config changed while it was reading.",
        ));
    }
    Ok(Some(data))
}

fn open(dir: &Path, uid: u32) -> io::Result<Option<Config>> {
    read_config(dir, uid, FILE)?
        .as_deref()
        .map(parse)
        .transpose()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnlineConfig {
    https_directory: String,
    managed_store: PathBuf,
    public_key: String,
}

fn parse_online(data: &[u8]) -> io::Result<OnlineConfig> {
    let value: OnlineConfig = serde_json::from_slice(data)
        .map_err(|_| io::Error::other("Malformed HTTPS startup update configuration."))?;
    if !value.managed_store.is_absolute()
        || value.managed_store.file_name().is_none()
        || value.public_key.len() != 64
        || !value
            .public_key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(io::Error::other(
            "Use an absolute managed store and a separately trusted Ed25519 key.",
        ));
    }
    release_verify::network::base_url(&value.https_directory)?;
    Ok(value)
}

#[derive(Debug, PartialEq, Eq)]
pub enum OnlineResult {
    Disabled,
    Current,
    Available(String),
}

/// Opt-in metadata check only. The HTTPS client cannot follow redirects and
/// this entry point has no apply argument or archive download.
pub fn check_online() -> io::Result<OnlineResult> {
    let Some(dir) = config_directory() else {
        return Ok(OnlineResult::Disabled);
    };
    let Some(data) = read_config(&dir, unsafe { libc::geteuid() }, ONLINE_FILE)? else {
        return Ok(OnlineResult::Disabled);
    };
    let c = parse_online(&data)?;
    Ok(
        match release_verify::network::check_metadata(
            &c.https_directory,
            &c.public_key,
            &c.managed_store,
        )? {
            Some(version) => OnlineResult::Available(version),
            None => OnlineResult::Current,
        },
    )
}

pub fn check() -> io::Result<ResultState> {
    let Some(dir) = config_directory() else {
        return Ok(ResultState::Disabled);
    };
    let Some(c) = open(&dir, unsafe { libc::geteuid() })? else {
        return Ok(ResultState::Disabled);
    };
    let candidate = match c {
        Config::Legacy(c) => release_verify::check_cached_update(
            &c.cache,
            SignedRelease {
                archive: &c.current_archive,
                manifest: &c.current_manifest,
                signature: &c.current_signature,
            },
            &c.public_key,
            &c.selection,
        )?,
        Config::Managed(c) => {
            release_verify::managed::check_cached_update(&c.managed_store, &c.cache, &c.public_key)?
        }
    };
    Ok(match candidate {
        Some(r) => ResultState::Available(r.version),
        None => ResultState::UpToDateInCache,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn startup_https_opt_in_has_no_archive_apply_or_offline_fallback_fields() {
        let cfg = format!(
            r#"{{"https_directory":"https://update.example/channel/","managed_store":"/test/store","public_key":"{}"}}"#,
            "a".repeat(64)
        );
        assert!(parse_online(cfg.as_bytes()).is_ok());
        for bad in [
            cfg.replace("https://", "http://"),
            cfg.replace("/test/store", "./store"),
            cfg.replace(r#""public_key":"#, r#""apply":true,"public_key":"#),
            cfg.replace(r#""public_key":"#, r#""cache":"/cache","public_key":"#),
        ] {
            assert!(parse_online(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn startup_cache_managed_config_cannot_mix_baselines() {
        let cfg = format!(
            r#"{{"cache":"/test/cache","managed_store":"/test/store","public_key":"{}"}}"#,
            "b".repeat(64)
        );
        assert!(matches!(parse(cfg.as_bytes()).unwrap(), Config::Managed(_)));
        for changed in [
            cfg.replace("/test/store", "./store"),
            cfg.replace("/test/store", "/"),
            cfg.replace("public_key", "package_key"),
            cfg.replace(
                r#""managed_store":"#,
                r#""managed_store":"/other","managed_store":"#,
            ),
            cfg.replace(r#""cache":"#, r#""selection":"/legacy","cache":"#),
            cfg.replace(r#""cache":"#, r#""current_archive":"/legacy","cache":"#),
        ] {
            assert!(parse(changed.as_bytes()).is_err(), "{changed}");
        }
    }

    #[test]
    fn startup_cache_requires_an_explicit_private_config() {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let dir = root.join("steamos-toolbox");
        assert!(open(&dir, uid).unwrap().is_none());
        assert!(!dir.exists());
        fs::create_dir(&dir).unwrap();
        let file = dir.join(FILE);
        let c = format!(
            r#"{{"cache":"/test/cache","selection":"/test/selection","public_key":"{}","current_archive":"/test/archive","current_manifest":"/test/manifest","current_signature":"/test/signature"}}"#,
            "a".repeat(64)
        );
        fs::write(&file, &c).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(open(&dir, uid).is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(open(&dir, uid).unwrap().is_some());
        assert_eq!(fs::read_to_string(&file).unwrap(), c);
        let other = dir.join("second-hardlink");
        fs::hard_link(&file, &other).unwrap();
        assert!(open(&dir, uid).is_err());
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        assert!(open(&dir, uid).is_err());
        fs::remove_file(&file).unwrap();
        fs::rename(&other, &file).unwrap();
        fs::write(
            &file,
            c.replace("\"cache\":", "\"cache\": \"/first\", \"cache\":"),
        )
        .unwrap();
        assert!(open(&dir, uid).is_err());
        fs::write(&file, c.replace("/test/cache", "../cache")).unwrap();
        assert!(open(&dir, uid).is_err());
    }
}
