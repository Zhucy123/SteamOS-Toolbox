//! Use only the official stable Decky catalogue and its hash-addressed CDN.
use crate::decky;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const CATALOGUE: &str = "https://plugins.deckbrew.xyz/plugins";
const CDN: &str = "https://cdn.tzatzikiweeb.moe/file/steam-deck-homebrew/versions/";
const META_LIMIT: u64 = 4 * 1024 * 1024;
const MAX_PACKAGE: u64 = 256 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct Plugin {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub versions: Vec<Release>,
}

#[derive(Debug, Deserialize)]
pub struct Release {
    pub name: String,
    pub hash: String,
    #[serde(default)]
    artifact: Option<String>,
}

fn safe_print(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn artifact(release: &Release) -> io::Result<String> {
    let h = &release.hash;
    if h.len() != 64 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(io::Error::other("The official entry has no valid SHA-256."));
    }
    let url = format!("{CDN}{}.zip", h.to_ascii_lowercase());
    if release.artifact.as_deref().is_some_and(|u| u != url) {
        return Err(io::Error::other(
            "The entry uses a nonstandard artifact location; use the upstream installer instead.",
        ));
    }
    Ok(url)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(360)))
        .timeout_recv_body(Some(Duration::from_secs(300)))
        .user_agent("SteamOS-Toolbox")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn read_catalogue(reader: impl Read) -> io::Result<Vec<Plugin>> {
    let mut data = Vec::new();
    reader.take(META_LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > META_LIMIT {
        return Err(io::Error::other("Decky catalogue exceeded its size limit."));
    }
    let mut items: Vec<Plugin> = serde_json::from_slice(&data).map_err(io::Error::other)?;
    items.retain(|p| p.id != 0 && safe_print(&p.name, 160));
    items.sort_unstable_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    Ok(items)
}

fn fetch(client: &ureq::Agent) -> io::Result<Vec<Plugin>> {
    let mut response = client.get(CATALOGUE).call().map_err(io::Error::other)?;
    read_catalogue(response.body_mut().as_reader())
}

pub fn catalogue() -> io::Result<Vec<Plugin>> {
    fetch(&agent())
}

impl Plugin {
    pub fn requires_root(&self) -> bool {
        self.tags.iter().any(|tag| tag.eq_ignore_ascii_case("root"))
    }
}

impl Release {
    pub fn downloadable(&self) -> bool {
        safe_print(&self.name, 100) && artifact(self).is_ok()
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    id: u32,
    version: String,
    folder: String,
    update: bool,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        let (selector, folder) = target
            .split_once('#')
            .ok_or("Use ID@VERSION#FOLDER from the official store page.")?;
        let (id, version) = selector.split_once('@').ok_or("Use ID@VERSION#FOLDER.")?;
        let id: u32 = id
            .parse()
            .ok()
            .filter(|id| *id > 0)
            .ok_or("Use a positive numeric store ID.")?;
        if !safe_print(version, 100) || version.contains('@') || !decky::folder_name(folder) {
            return Err("Use an exact published version and a plain plugin folder name.");
        }
        let update = match op {
            "decky-store-install" => false,
            "decky-store-update" => true,
            _ => return Err("Unknown Decky store operation."),
        };
        Ok(Self {
            id,
            version: version.into(),
            folder: folder.into(),
            update,
        })
    }

    pub fn describe(&self, en: bool) -> String {
        let (id, version, folder) = (self.id, &self.version, &self.folder);
        match (en, self.update) {
            (true, false) => format!(
                "Install official Decky catalogue plugin #{id}, version {version}, into {folder}. Download and verify SHA-256; Decky must be inactive. No elevation."
            ),
            (true, true) => format!(
                "Update {folder} to official Decky catalogue plugin #{id}, version {version}; verify SHA-256 and keep the previous directory. Decky must be inactive."
            ),
            (false, false) => format!(
                "从官方 Decky 商店下载插件 #{id} 的 {version}，校验 SHA-256 后装入 {folder}。需停用 Decky，不提权。"
            ),
            (false, true) => format!(
                "从官方 Decky 商店将 {folder} 更新为插件 #{id} 的 {version}，校验 SHA-256 并保留原目录。需停用 Decky。"
            ),
        }
    }

    fn resolve<'a>(&self, items: &'a [Plugin]) -> io::Result<(&'a Plugin, &'a Release)> {
        let mut p = items.iter().filter(|p| p.id == self.id);
        let plugin = p
            .next()
            .ok_or_else(|| io::Error::other("Plugin ID not found in the official catalogue."))?;
        if p.next().is_some() || plugin.requires_root() {
            return Err(io::Error::other(
                "Ambiguous catalogue entry or plugin requires root.",
            ));
        }
        let mut v = plugin.versions.iter().filter(|v| v.name == self.version);
        let version = v
            .next()
            .ok_or_else(|| io::Error::other("Exact plugin version not found."))?;
        if v.next().is_some() {
            return Err(io::Error::other("The requested version is ambiguous."));
        }
        Ok((plugin, version))
    }

    pub fn execute(&self, cancel: &AtomicBool) -> io::Result<std::path::PathBuf> {
        decky::check_installation_ready()?;
        cancelled(cancel)?;
        let client = agent();
        let items = fetch(&client)?;
        let (plugin, release) = self.resolve(&items)?;
        let url = artifact(release)?;
        cancelled(cancel)?;
        let mut response = client.get(&url).call().map_err(io::Error::other)?;
        let temp = tempfile::Builder::new()
            .prefix("steamos-decky-store-")
            .tempdir()?;
        let file = temp.path().join("plugin.zip");
        copy_package(
            response.body_mut().as_reader(),
            std::fs::File::create(&file)?,
            &release.hash,
            cancel,
        )?;
        cancelled(cancel)?;
        decky::Request::install_from_store(
            &self.folder,
            file,
            release.hash.to_ascii_lowercase(),
            &plugin.name,
            self.update,
        )?
        .execute()
    }
}

fn cancelled(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Cancelled before plugin files were changed.",
        ))
    } else {
        Ok(())
    }
}

fn copy_package(
    mut body: impl Read,
    mut out: impl Write,
    wanted: &str,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        cancelled(cancel)?;
        let n = body.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_PACKAGE {
            return Err(io::Error::other("Plugin exceeded download size limit."));
        }
        hash.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
    }
    if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(wanted) {
        return Err(io::Error::other(
            "Plugin did not match the official catalogue SHA-256.",
        ));
    }
    cancelled(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_exact_id_version_checksum_and_the_official_cdn() {
        let data = format!(
            r#"[{{"id":2,"name":"Sample","tags":[],"versions":[{{"name":"1.2","hash":"{}"}}]}}]"#,
            "a".repeat(64)
        );
        let list = read_catalogue(data.as_bytes()).unwrap();
        let r = Request::parse("decky-store-install", "2@1.2#Sample").unwrap();
        let (_, v) = r.resolve(&list).unwrap();
        assert!(artifact(v).unwrap().starts_with(CDN));
        assert!(
            Request::parse("decky-store-install", "2@latest#Sample")
                .unwrap()
                .resolve(&list)
                .is_err()
        );
        assert!(Request::parse("decky-store-update", "2@1.2#../Sample").is_err());
        assert!(
            artifact(&Release {
                name: "1".into(),
                hash: "a".repeat(64),
                artifact: Some("https://elsewhere.example/p.zip".into())
            })
            .is_err()
        );
        let root = data.replace(r#""tags":[]"#, r#""tags":["root"]"#);
        assert!(
            r.resolve(&read_catalogue(root.as_bytes()).unwrap())
                .is_err()
        );
    }

    #[test]
    fn streaming_download_rejects_bad_bytes_and_cancellation() {
        let data = b"sample ZIP bytes";
        let sha = format!("{:x}", Sha256::digest(data));
        let mut out = Vec::new();
        copy_package(&data[..], &mut out, &sha, &AtomicBool::new(false)).unwrap();
        assert_eq!(out, data);
        assert!(
            copy_package(
                &data[..],
                io::sink(),
                &"a".repeat(64),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        let c = AtomicBool::new(true);
        assert_eq!(
            copy_package(&data[..], io::sink(), &sha, &c)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }
}
