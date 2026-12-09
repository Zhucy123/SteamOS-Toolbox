use std::{env, fs};

#[derive(Debug)]
pub struct System {
    pub os: Option<String>,
    pub kernel: Option<String>,
    pub device: Option<String>,
    pub memory: Option<u64>,
    pub root_readonly: Option<bool>,
}

fn read_trimmed(path: &str) -> Option<String> {
    let data = fs::read_to_string(path).ok()?;
    let data = data.trim();
    (!data.is_empty()).then(|| data.to_owned())
}

fn property(text: &str, key: &str) -> Option<String> {
    let (k, v) = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(k, _)| *k == key)?;
    let _ = k;
    Some(v.trim().trim_matches('"').to_owned())
}

fn root_readonly(mountinfo: &str) -> Option<bool> {
    // mountinfo field 5 is mount point; field 6 contains per-mount options.
    mountinfo
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(4);
            (fields.next()? == "/").then(|| fields.next()).flatten()
        })
        .next_back()
        .and_then(|opts| {
            opts.split(',').find_map(|v| match v {
                "ro" => Some(true),
                "rw" => Some(false),
                _ => None,
            })
        })
}

pub fn inspect() -> System {
    let os = fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .ok()
        .and_then(|text| property(&text, "PRETTY_NAME").or_else(|| property(&text, "NAME")));
    let kernel =
        read_trimmed("/proc/sys/kernel/osrelease").map(|v| format!("{} · {v}", env::consts::ARCH));
    let device = read_trimmed("/sys/class/dmi/id/product_name");
    let memory = fs::read_to_string("/proc/meminfo").ok().and_then(|text| {
        text.lines()
            .find_map(|line| line.strip_prefix("MemTotal:"))
            .and_then(|line| {
                line.split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()?
                    .checked_mul(1024)
            })
    });
    let root_readonly = fs::read_to_string("/proc/self/mountinfo")
        .ok()
        .and_then(|m| root_readonly(&m));
    System {
        os,
        kernel,
        device,
        memory,
        root_readonly,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only_is_mount_option_not_substring() {
        assert_eq!(
            root_readonly(
                "1 0 0:1 / / ro,nosuid - ext4 /dev/root rw\n2 1 0:2 / /home rw - ext4 /dev/home rw"
            ),
            Some(true)
        );
        assert_eq!(
            root_readonly("1 0 0:1 / / rw - ext4 /dev/root rw"),
            Some(false)
        );
        assert_eq!(
            root_readonly("1 0 0:1 / /home rw - ext4 /dev/home rw"),
            None
        );
    }
    #[test]
    fn property_does_not_evaluate_shell() {
        assert_eq!(
            property("PRETTY_NAME=\"SteamOS $(ignored)\"\n", "PRETTY_NAME").as_deref(),
            Some("SteamOS $(ignored)")
        );
    }
}
