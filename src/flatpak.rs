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
    let mut child = match Command::new("flatpak")
        .args([
            "list",
            "--app",
            "--columns=application,name,version,installation",
        ])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Status::Missing,
        Err(_) => return Status::Failed,
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Status::Failed;
    };
    // Drain concurrently; otherwise a full pipe could keep the child from exiting.
    let drain = thread::spawn(move || {
        use io::Read;
        let mut output = Vec::new();
        stdout
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut output)
            .map(|_| output)
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let Some(status) = status else {
        return Status::TimedOut;
    };
    // Wait only until the same deadline, even if a descendant keeps stdout open.
    while !drain.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    if !drain.is_finished() {
        return Status::TimedOut;
    }
    match (status.success(), drain.join()) {
        (true, Ok(Ok(output))) if output.len() <= 4 * 1024 * 1024 => {
            let text = String::from_utf8_lossy(&output);
            let apps = parse(&text);
            if apps.is_empty() && !text.trim().is_empty() {
                Status::Failed
            } else {
                Status::Available(apps)
            }
        }
        _ => Status::Failed,
    }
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

fn run(scope: Scope, args: &[&str]) -> Result<(), String> {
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
