use crate::catalog;
use std::{
    io,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub version: String,
    pub installation: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Available(Vec<App>),
    Missing,
    TimedOut,
    Failed,
}

fn parse(text: &str) -> Vec<App> {
    let mut result: Vec<_> = text
        .lines()
        .filter_map(|row| {
            let fields: Vec<_> = row.split('\t').collect();
            let [id, name, version, installation] = fields.as_slice() else {
                return None;
            };
            let id = id.trim();
            if !id.contains('.') || id.chars().any(char::is_whitespace) {
                return None;
            }
            Some(App {
                id: id.to_owned(),
                name: name.trim().to_owned(),
                version: version.trim().to_owned(),
                installation: installation.trim().to_owned(),
            })
        })
        .collect();
    result.sort_by(|a, b| a.id.cmp(&b.id).then(a.installation.cmp(&b.installation)));
    result
}

pub fn installed() -> Status {
    installed_for(None)
}

pub fn installed_for(scope: Option<Scope>) -> Status {
    let mut command = Command::new("flatpak");
    if let Some(scope) = scope {
        command.arg(scope.flag());
    }
    command.args([
        "list",
        "--app",
        "--columns=application,name,version,installation",
    ]);
    match read_columns(command, Duration::from_secs(8)) {
        Ok(text) => {
            let apps = parse(&text);
            if apps.is_empty() && !text.trim().is_empty() {
                Status::Failed
            } else {
                Status::Available(apps)
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Status::Missing,
        Err(e) if e.kind() == io::ErrorKind::TimedOut => Status::TimedOut,
        Err(_) => Status::Failed,
    }
}

pub(crate) fn read_columns(mut command: Command, timeout: Duration) -> io::Result<String> {
    use std::os::unix::process::CommandExt;
    let mut child = command
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let limit = 4 * 1024 * 1024;
    let drain = thread::spawn(move || {
        use io::Read;
        let mut output = Vec::new();
        stdout
            .take(limit + 1)
            .read_to_end(&mut output)
            .map(|_| output)
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => {
                return Err(io::Error::other(format!("Flatpak lookup failed: {status}")));
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            result => {
                // Timeout applies to this lookup group, not unrelated Flatpak operations.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.wait();
                return match result {
                    Err(e) => Err(e),
                    _ => Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Flatpak lookup timed out",
                    )),
                };
            }
        }
    }
    while !drain.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    if !drain.is_finished() {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Flatpak output timed out",
        ));
    }
    let output = drain
        .join()
        .map_err(|_| io::Error::other("Could not read Flatpak output"))??;
    if output.len() as u64 > limit {
        return Err(io::Error::other("Flatpak lookup exceeded the output limit"));
    }
    String::from_utf8(output).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_user_and_system_installations_separate_and_preserves_blank_version() {
        let entries = parse(
            "Application ID\tName\tVersion\tInstallation\norg.x.App\tX\t1\tuser\norg.x.App\tX\t\tsystem\n",
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].version, "");
        assert_eq!(entries[1].installation, "user");
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Scope {
    User,
    System,
}

impl Scope {
    pub fn flag(self) -> &'static str {
        match self {
            Self::User => "--user",
            Self::System => "--system",
        }
    }
}

pub fn valid_app(id: &str) -> bool {
    let fields: Vec<_> = id.split('.').collect();
    fields.len() >= 3
        && id.len() <= 255
        && fields.iter().all(|field| {
            field
                .as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
                && field
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        })
}

pub(crate) fn run(scope: Scope, args: &[&str]) -> Result<(), String> {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;
    // Keep stderr bounded; Flatpak can report a long list of dependencies.
    let mut child = Command::new("flatpak")
        .arg(scope.flag())
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Flatpak: {e}"))?;
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut tail = Vec::new();
        let mut reader = BufReader::new(stderr);
        loop {
            let Ok(bytes) = reader.fill_buf() else { break };
            let n = bytes.len();
            if n == 0 {
                break;
            }
            tail.extend_from_slice(bytes);
            if tail.len() > 4096 {
                tail.drain(..tail.len() - 4096);
            }
            reader.consume(n);
        }
        let _ = tx.send(String::from_utf8_lossy(&tail).trim().to_owned());
    });
    let deadline = Instant::now() + Duration::from_secs(1800);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(80)),
            result => {
                // The child is its group leader. Signal only the group we started.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGTERM);
                }
                thread::sleep(Duration::from_millis(200));
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.wait();
                return Err(match result {
                    Err(e) => e.to_string(),
                    _ => "Flatpak timed out (30 min); refresh inventory before retrying.".into(),
                });
            }
        }
    };
    if status.success() {
        Ok(())
    } else {
        let detail = rx
            .recv_timeout(Duration::from_millis(250))
            .unwrap_or_default();
        Err(format!("Flatpak ({status}): {detail}"))
    }
}

pub fn add_flathub(scope: Scope) -> Result<(), String> {
    run(
        scope,
        &[
            "remote-add",
            "--noninteractive",
            "--if-not-exists",
            "flathub",
            "https://dl.flathub.org/repo/flathub.flatpakrepo",
        ],
    )
}

pub fn app_ids(input: &str) -> Result<Vec<String>, &'static str> {
    let mut ids = Vec::new();
    for id in input.split(',').map(str::trim) {
        if !valid_app(id) || ids.len() >= 40 {
            return Err("Use up to 40 exact Flatpak application IDs, separated by commas.");
        }
        if !ids.iter().any(|existing| existing == id) {
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}

pub fn install(scope: Scope, ids: &[String]) -> Result<(), String> {
    if ids.is_empty() || !ids.iter().all(|id| valid_app(id)) {
        return Err("Invalid Flatpak application ID.".into());
    }
    let mut args = vec!["install", "--noninteractive", "--app", "flathub"];
    args.extend(ids.iter().map(String::as_str));
    run(scope, &args)
}

fn stable_refs(scope: Scope, runtime: bool) -> Result<std::collections::BTreeSet<String>, String> {
    let architecture = format!("--arch={}", std::env::consts::ARCH);
    let mut cmd = Command::new("flatpak");
    cmd.args([
        scope.flag(),
        "remote-ls",
        if runtime { "--runtime" } else { "--app" },
        &architecture,
        "--columns=application,branch",
        "flathub",
    ]);
    let rows = read_columns(cmd, Duration::from_secs(30))
        .map_err(|e| format!("Could not verify the selected Flathub catalogue: {e}"))?;
    let mut refs = std::collections::BTreeSet::new();
    for row in rows.lines().filter(|s| !s.trim().is_empty()) {
        let Some((id, branch)) = row.split_once('\t') else {
            return Err("Unexpected Flathub catalogue row; nothing was installed.".into());
        };
        if id == "Application ID" && branch == "Branch" {
            continue;
        }
        if !id.contains('.') || id.chars().any(char::is_whitespace) || branch.is_empty() {
            return Err("Unexpected Flathub catalogue row; nothing was installed.".into());
        }
        if branch == "stable" && valid_app(id) {
            refs.insert(id.to_owned());
        }
    }
    Ok(refs)
}

#[derive(Debug)]
pub struct SearchHit {
    pub id: String,
    pub name: String,
    pub installed: bool,
}

pub fn search_online(scope: Scope, query: &str) -> Result<Vec<SearchHit>, String> {
    let query = query.trim();
    if !(2..=80).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err("Enter 2–80 search characters.".into());
    }
    let mut cmd = Command::new("flatpak");
    let architecture = format!("--arch={}", std::env::consts::ARCH);
    cmd.args([
        scope.flag(),
        "remote-ls",
        "--app",
        &architecture,
        "--columns=application,name,branch",
        "flathub",
    ]);
    let rows = read_columns(cmd, Duration::from_secs(30))
        .map_err(|e| format!("Could not read Flathub catalogue: {e}"))?;
    let query = query.to_lowercase();
    let installed = match installed_for(Some(scope)) {
        Status::Available(apps) => apps,
        _ => return Err("Could not verify installed apps in the selected scope.".into()),
    };
    let mut found = std::collections::BTreeMap::new();
    for line in rows.lines() {
        let [id, name, "stable"] = line.split('\t').collect::<Vec<_>>()[..] else {
            continue;
        };
        if !valid_app(id)
            || (!id.to_lowercase().contains(&query) && !name.to_lowercase().contains(&query))
        {
            continue;
        }
        let label = name
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect::<String>();
        let key = (id.to_lowercase() != query, id.to_owned());
        found.entry(key).or_insert_with(|| SearchHit {
            id: id.to_owned(),
            name: if label.trim().is_empty() {
                id.to_owned()
            } else {
                label
            },
            installed: installed.iter().any(|app| app.id == id),
        });
    }
    Ok(found.into_values().take(30).collect())
}

pub fn online_install(scope: Scope, id: &str) -> Result<(), String> {
    if !valid_app(id) || !stable_refs(scope, false)?.contains(id) {
        return Err("This exact stable app is not available in the selected Flathub scope.".into());
    }
    run(
        scope,
        &[
            "install",
            "--noninteractive",
            "flathub",
            &format!("app/{id}//stable"),
        ],
    )
}

pub fn catalog_install(scope: Scope, ids: &[String]) -> Result<String, String> {
    if ids.is_empty() || !ids.iter().all(|id| valid_app(id)) {
        return Err("Invalid Flatpak application ID.".into());
    }
    let Status::Available(installed) = installed_for(Some(scope)) else {
        return Err(
            "Could not verify applications already installed in the selected scope.".into(),
        );
    };
    let selected: std::collections::BTreeSet<&str> =
        ids.iter().map(|id| catalog::canon(id)).collect();
    let already = |primary: &str| {
        installed
            .iter()
            .any(|app| catalog::matches_id(primary, &app.id))
    };
    let needs_addon = selected.iter().any(|id| catalog::has_addon(id));
    let remote_apps = if selected.iter().any(|id| !already(id)) {
        stable_refs(scope, false)?
    } else {
        Default::default()
    };
    let mut changes = Vec::new();
    for id in selected {
        if already(id) {
            continue;
        }
        let available = std::iter::once(id)
            .chain(catalog::candidates(id).iter().copied())
            .find(|candidate| remote_apps.contains(*candidate))
            .ok_or_else(|| {
                format!("No verified stable Flatpak for {id}; nothing was installed.")
            })?;
        changes.push(format!("app/{available}//stable"));
    }
    if needs_addon {
        if !stable_refs(scope, true)?.contains(catalog::FCITX_ADDON) {
            return Err(
                "The stable Fcitx 5 Chinese add-on is unavailable; nothing was installed.".into(),
            );
        }
        changes.push(format!("runtime/{}//stable", catalog::FCITX_ADDON));
    }
    if changes.is_empty() {
        return Ok("The selected apps are already installed in this scope.".into());
    }
    // Exact refs in a single transaction. A failed install never triggers an alias retry.
    let mut args = vec!["install", "--noninteractive", "flathub"];
    args.extend(changes.iter().map(String::as_str));
    run(scope, &args)?;
    Ok(changes.join(", "))
}

pub fn uninstall(scope: Scope, ids: &[String]) -> Result<(), String> {
    if ids.is_empty() || !ids.iter().all(|id| valid_app(id)) {
        return Err("Invalid Flatpak application ID.".into());
    }
    // Do not add --delete-data, --unused, --all or --force-remove.
    let mut args = vec!["uninstall", "--noninteractive", "--app"];
    args.extend(ids.iter().map(String::as_str));
    run(scope, &args)
}

pub fn update(scope: Scope) -> Result<(), String> {
    run(scope, &["update", "--noninteractive"])
}

#[cfg(test)]
mod action_tests {
    use super::*;

    #[test]
    fn batch_ids_are_deduplicated_and_reject_the_entire_list_on_error() {
        assert_eq!(
            app_ids("org.x.App, org.x.Second, org.x.App").unwrap(),
            ["org.x.App", "org.x.Second"]
        );
        assert!(app_ids("org.x.App,--all").is_err());
        assert!(app_ids("org.x.App,").is_err());
    }

    #[test]
    fn only_application_ids_are_accepted() {
        for (zh, en, id) in crate::catalog::APPS {
            assert!(valid_app(id), "{zh}, {en}, {id}");
        }
        for id in [
            "--all",
            "app/org.foo.Bar",
            "org.foo.Bar;ls",
            "foo..Bar",
            "org.foo.Bar\n",
        ] {
            assert!(!valid_app(id), "{id}");
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Mirror {
    pub key: &'static str,
    pub label: &'static str,
    pub url: &'static str,
}

pub const MIRRORS: [Mirror; 5] = [
    Mirror {
        key: "official",
        label: "Official Flathub",
        url: "https://dl.flathub.org/repo/",
    },
    Mirror {
        key: "ustc",
        label: "USTC",
        url: "https://mirrors.ustc.edu.cn/flathub/",
    },
    Mirror {
        key: "ustc-unicom",
        label: "USTC Unicom",
        url: "https://unicom.mirrors.ustc.edu.cn/flathub/",
    },
    Mirror {
        key: "ustc-mobile",
        label: "USTC Mobile",
        url: "https://mobile.mirrors.ustc.edu.cn/flathub/",
    },
    Mirror {
        key: "cernet",
        label: "CERNET",
        url: "https://mirrors.cernet.edu.cn/flathub/",
    },
];

pub fn mirror(key: &str) -> Result<Mirror, &'static str> {
    MIRRORS
        .iter()
        .find(|m| m.key == key)
        .copied()
        .ok_or("Choose official, ustc, ustc-unicom, ustc-mobile or cernet.")
}

struct Remote {
    url: String,
    options: String,
}

fn parse_flathub(text: &str) -> Result<Remote, String> {
    let mut rows = text.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        (fields.next()?.trim() == "flathub").then_some(fields)
    });
    let mut fields = rows
        .next()
        .ok_or("Flathub is not configured in this installation.")?;
    if rows.next().is_some() {
        return Err("More than one Flathub remote found.".into());
    }
    let url = fields.next().unwrap_or_default().trim();
    // Only a web URL can be saved/restored as part of this workflow; never an
    // option, file URL, or a credential-bearing custom URL.
    let secure_web = url.starts_with("https://")
        && !url.bytes().any(|b| {
            b.is_ascii_whitespace() || b.is_ascii_control() || matches!(b, b'@' | b'?' | b'#')
        })
        && url.len() <= 2048;
    if !secure_web {
        return Err("Flathub has a nonstandard URL; refusing to replace it automatically.".into());
    }
    let options = fields.next().unwrap_or_default().trim();
    if options
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .any(|x| x == "no-gpg-verify")
    {
        return Err("Signature verification is disabled for this Flathub remote. Fix its trust configuration first.".into());
    }
    Ok(Remote {
        url: url.to_owned(),
        options: options.to_owned(),
    })
}

fn remote(scope: Scope) -> Result<Remote, String> {
    use std::io::Read;
    let mut child = Command::new("flatpak")
        .args([scope.flag(), "remotes", "--columns=name:f,url:f,options:f"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Flatpak: {e}"))?;
    let out = child.stdout.take().ok_or("Cannot read Flatpak remotes.")?;
    let cap = 512 * 1024;
    let join = thread::spawn(move || {
        let mut buf = Vec::new();
        out.take(cap + 1).read_to_end(&mut buf).map(|_| buf)
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(exit)) if exit.success() => break,
            Ok(Some(exit)) => return Err(format!("Flatpak remotes: {exit}")),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Flatpak remote lookup failed or timed out.".into());
            }
        }
    }
    while !join.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    if !join.is_finished() {
        return Err("Flatpak remote output timed out.".into());
    }
    let bytes = join
        .join()
        .map_err(|_| "Flatpak remote output could not be read.")?
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > cap {
        return Err("Flatpak remote output is too large.".into());
    }
    parse_flathub(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
}

pub(crate) fn require_official_flathub(scope: Scope) -> Result<(), String> {
    let configured = remote(scope)?;
    if !equal_url(&configured.url, "https://dl.flathub.org/repo/") {
        return Err("This action uses the official signed Flathub remote only. Select Official Flathub first.".into());
    }
    Ok(())
}

fn equal_url(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

pub fn set_mirror(scope: Scope, selected: Mirror) -> Result<(), String> {
    // An added or existing remote must have a trusted key. Never import keys
    // from a mirror, disable signature checks, or touch another remote.
    let old = remote(scope)?;
    if equal_url(&old.url, selected.url) {
        return Ok(());
    }
    let new_url = format!("--url={}", selected.url);
    run(scope, &["remote-modify", &new_url, "flathub"])?;
    let refreshed = (|| {
        let now = remote(scope)?;
        if !equal_url(&now.url, selected.url) || now.options != old.options {
            return Err("Unexpected Flathub URL or trust options after switching.".into());
        }
        run(
            scope,
            &["update", "--noninteractive", "--appstream", "flathub"],
        )
    })();
    if let Err(error) = refreshed {
        // Do not overwrite a concurrent remote edit. Restore just the original
        // URL when the attempted change can still be attributed to this call.
        if remote(scope).is_ok_and(|r| equal_url(&r.url, selected.url) && r.options == old.options)
        {
            let original = format!("--url={}", old.url);
            if run(scope, &["remote-modify", &original, "flathub"]).is_ok()
                && remote(scope)
                    .is_ok_and(|r| equal_url(&r.url, &old.url) && r.options == old.options)
            {
                return Err(format!(
                    "Mirror refresh failed; previous URL restored. {error}"
                ));
            }
        }
        return Err(format!(
            "Mirror refresh failed and automatic rollback could not be verified. Review Flathub before retrying. {error}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod mirror_tests {
    use super::*;
    #[test]
    fn mirror_allows_only_known_sources_and_preserves_secure_remotes() {
        assert_eq!(
            mirror("ustc").unwrap().url,
            "https://mirrors.ustc.edu.cn/flathub/"
        );
        assert!(mirror("https://other.example").is_err());
        assert!(
            parse_flathub("flathub\thttps://dl.flathub.org/repo/\tsystem,no-gpg-verify").is_err()
        );
        assert!(parse_flathub("flathub\thttps://someone:secret@example.com/\tuser").is_err());
        let remote = parse_flathub(
            "custom\thttps://example.com/\tsystem\nflathub\thttps://dl.flathub.org/repo/\tuser",
        )
        .unwrap();
        assert_eq!(remote.options, "user");
    }
}
