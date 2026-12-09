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
