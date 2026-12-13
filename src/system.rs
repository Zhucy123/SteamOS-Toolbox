use std::{env, fs};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    SteamOs,
    OtherLinux,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceFamily {
    SteamDeck,
    Other,
    Unknown,
}

/// The build target controls eligibility of this version's platform-specific
/// artifacts. Do not infer firmware or hardware compatibility from OS ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildArchitecture {
    X86_64,
    Aarch64,
    Other,
}

impl BuildArchitecture {
    pub fn from_name(name: &str) -> Self {
        match name {
            "x86_64" => Self::X86_64,
            "aarch64" => Self::Aarch64,
            _ => Self::Other,
        }
    }

    pub fn current() -> Self {
        Self::from_name(env::consts::ARCH)
    }

    pub fn allows_platform_tools(self) -> bool {
        self == Self::X86_64
    }
}

#[derive(Debug)]
pub struct System {
    pub os: Option<String>,
    pub os_id: Option<String>,
    pub version: Option<String>,
    pub host_os: HostOs,
    pub build_architecture: BuildArchitecture,
    pub vendor: Option<String>,
    pub family: DeviceFamily,
    pub kernel: Option<String>,
    pub device: Option<String>,
    pub memory: Option<u64>,
    pub root_readonly: Option<bool>,
}

impl System {
    /// Firmware placeholders are common on custom PCs. They are useful in
    /// diagnostics but shouldn't be presented as the name of the computer.
    pub fn display_name(&self) -> &str {
        if self.family == DeviceFamily::SteamDeck {
            return "Steam Deck";
        }
        [
            self.device.as_deref(),
            self.vendor.as_deref(),
            self.os.as_deref(),
            self.os_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| {
            !matches!(
                s.to_ascii_lowercase().as_str(),
                "" | "unknown"
                    | "none"
                    | "default string"
                    | "system product name"
                    | "system manufacturer"
                    | "to be filled by o.e.m."
            )
        })
        .unwrap_or("Linux")
    }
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

fn classify_os(id: Option<&str>) -> HostOs {
    match id.filter(|id| !id.is_empty()) {
        Some("steamos") => HostOs::SteamOs,
        Some(_) => HostOs::OtherLinux,
        None => HostOs::Unknown,
    }
}

fn classify_device(vendor: Option<&str>, product: Option<&str>) -> DeviceFamily {
    match (vendor, product) {
        (Some(vendor), Some(product))
            if vendor.eq_ignore_ascii_case("Valve")
                && ["Jupiter", "Galileo", "Steam Deck"]
                    .iter()
                    .any(|p| product.eq_ignore_ascii_case(p)) =>
        {
            DeviceFamily::SteamDeck
        }
        (Some(_), Some(_)) => DeviceFamily::Other,
        _ => DeviceFamily::Unknown,
    }
}

pub fn inspect() -> System {
    let release = fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default();
    let os = property(&release, "PRETTY_NAME").or_else(|| property(&release, "NAME"));
    let os_id = property(&release, "ID");
    let version = property(&release, "VERSION_ID");
    let host_os = classify_os(os_id.as_deref());
    let kernel = read_trimmed("/proc/sys/kernel/osrelease");
    let device = read_trimmed("/sys/class/dmi/id/product_name");
    let vendor = read_trimmed("/sys/class/dmi/id/sys_vendor");
    let family = classify_device(vendor.as_deref(), device.as_deref());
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
        os_id,
        version,
        host_os,
        build_architecture: BuildArchitecture::current(),
        vendor,
        family,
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
    fn steamos_identity_is_independent_of_hardware_family() {
        let handheld = r#"ID=steamos
VERSION_ID=3.8
PRETTY_NAME="SteamOS""#;
        let id = property(handheld, "ID");
        assert_eq!(classify_os(id.as_deref()), HostOs::SteamOs);
        assert_eq!(
            classify_device(Some("Valve"), Some("Galileo")),
            DeviceFamily::SteamDeck
        );
        assert_eq!(
            classify_device(Some("LENOVO"), Some("Legion Go S")),
            DeviceFamily::Other
        );
        assert_eq!(
            classify_device(Some("Generic"), Some("Jupiter")),
            DeviceFamily::Other
        );
        assert_eq!(
            classify_device(None, Some("Galileo")),
            DeviceFamily::Unknown
        );
        // A fork, compatible desktop OS, or machine model alone is not SteamOS.
        let fork = property("ID=bazzite\nID_LIKE=steamos", "ID");
        assert_eq!(classify_os(fork.as_deref()), HostOs::OtherLinux);
        assert_eq!(classify_os(None), HostOs::Unknown);
    }

    #[test]
    fn desktop_labels_use_available_hardware_then_os() {
        let mut pc = System {
            os: Some("SteamOS".into()),
            os_id: Some("steamos".into()),
            version: None,
            host_os: HostOs::SteamOs,
            build_architecture: BuildArchitecture::X86_64,
            vendor: Some("LENOVO".into()),
            device: Some("Legion Go S".into()),
            family: DeviceFamily::Other,
            kernel: None,
            memory: None,
            root_readonly: None,
        };
        assert_eq!(pc.display_name(), "Legion Go S");
        pc.device = Some("System Product Name".into());
        assert_eq!(pc.display_name(), "LENOVO");
        pc.vendor = Some("To Be Filled By O.E.M.".into());
        assert_eq!(pc.display_name(), "SteamOS");
        pc.device = None;
        pc.vendor = None;
        pc.family = DeviceFamily::Unknown;
        assert_eq!(pc.display_name(), "SteamOS");
    }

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
