//! Pause and restore one existing zram-generator swap unit via systemd.
use crate::ntfs_session::{lock, private_dir};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    proxy::{CacheProperties, MethodFlags},
    zvariant::OwnedObjectPath,
};

const SERVICE: &str = "org.freedesktop.systemd1";
const UNIT: &str = "org.freedesktop.systemd1.Unit";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const MIN_MEM_KIB: u64 = 512 * 1024;

#[derive(Debug, Clone)]
pub struct Request {
    n: u8,
    pause: bool,
}

impl Request {
    pub fn parse(op: &str, target: &str) -> Result<Self, &'static str> {
        let n = target
            .strip_prefix("zram")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|n| *n < 32 && format!("zram{n}") == target)
            .ok_or("Choose a ZRAM device from zram0 to zram31; no paths or unit names.")?;
        let pause = match op {
            "zram-pause" => true,
            "zram-resume" => false,
            _ => return Err("Unknown ZRAM runtime action."),
        };
        Ok(Self { n, pause })
    }

    pub fn describe(&self, en: bool) -> String {
        let text = match (self.pause, en) {
            (true, true) => {
                "Pause this existing systemd ZRAM swap. It must be unused and there must be enough free memory. Requires existing system authorization; will not wait for a password prompt after checking memory. Other swap and boot settings are untouched."
            }
            (true, false) => {
                "暂停系统已配置的这个 ZRAM 交换设备。必须没有被使用且可用内存充足；暂停需要已有系统权限，不会在内存检查后等待授权。不触及其他交换设备或启动设置。"
            }
            (false, true) => {
                "Resume only the same unchanged ZRAM unit paused by this Toolbox in the current session. System authorization may be required. Do not change startup settings."
            }
            (false, false) => {
                "只恢复本工具箱在当前会话暂停、且配置未改动的同一 ZRAM 单元。系统可能要求授权。不改变启动设置。"
            }
        };
        format!("{text}\n\n{}", self.device())
    }

    fn device(&self) -> String {
        format!("zram{}", self.n)
    }
    fn unit(&self) -> String {
        format!("dev-zram{}.swap", self.n)
    }

    pub fn execute(&self) -> io::Result<String> {
        let uid = unsafe { libc::geteuid() };
        if uid == 0 {
            return Err(io::Error::other(
                "Run the Toolbox as a regular desktop user.",
            ));
        }
        let runtime = PathBuf::from(format!("/run/user/{uid}"));
        private_dir(&runtime, uid)?;
        let folder = runtime.join("steamos-toolbox-zram");
        match fs::DirBuilder::new().mode(0o700).create(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        private_dir(&folder, uid)?;
        let _lock = lock(&folder.join(format!("{}.lock", self.device())), uid)?;
        let control = Systemd::get(self)?;
        self.apply(&control, &folder.join(format!("{}.json", self.device())))?;
        Ok(format!(
            "{} {}",
            self.device(),
            if self.pause {
                "paused for this session"
            } else {
                "resumed"
            }
        ))
    }

    fn apply(&self, api: &impl Control, receipt: &Path) -> io::Result<()> {
        let (fingerprint, active) = api.unit_state()?;
        let swap = api.swap_use()?;
        if self.pause {
            if !active || swap != Some(0) {
                return Err(io::Error::other(
                    "The selected ZRAM swap is not active and unused. Pause refused.",
                ));
            }
            let (available, total) = api.memory()?;
            if total == 0 || available < MIN_MEM_KIB.max(total / 10) {
                return Err(io::Error::other(
                    "Not enough available memory to pause ZRAM safely.",
                ));
            }
            let ready = PauseRecord {
                unit: self.unit(),
                fingerprint: fingerprint.clone(),
            };
            match read_record(receipt)? {
                Some(old) if old != ready => {
                    return Err(io::Error::other(
                        "Previous ZRAM state no longer matches this unit.",
                    ));
                }
                Some(_) => {}
                None => write_record(receipt, &ready)?,
            }
            // Recheck just before submitting the system request; never force-stop.
            if api.unit_state()? != (fingerprint.clone(), true) || api.swap_use()? != Some(0) {
                return Err(io::Error::other("ZRAM state changed before pause."));
            }
            let (available, total) = api.memory()?;
            if total == 0 || available < MIN_MEM_KIB.max(total / 10) {
                return Err(io::Error::other("Memory pressure changed before pause."));
            }
            api.transition(false, &fingerprint)?;
            if api.swap_use()?.is_some() || api.unit_state()? != (fingerprint, false) {
                return Err(io::Error::other(
                    "Pause was not verified. The recovery receipt was kept.",
                ));
            }
        } else {
            let prev = read_record(receipt)?.ok_or_else(|| {
                io::Error::other("No pause record for this device in the current session.")
            })?;
            if prev.unit != self.unit()
                || prev.fingerprint != fingerprint
                || active
                || swap.is_some()
            {
                return Err(io::Error::other(
                    "The ZRAM unit changed or is already active. Nothing was started.",
                ));
            }
            api.transition(true, &fingerprint)?;
            if api.swap_use()?.is_none() || api.unit_state()? != (fingerprint, true) {
                return Err(io::Error::other(
                    "Resume was not verified. The recovery receipt was kept.",
                ));
            }
            fs::remove_file(receipt)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PauseRecord {
    unit: String,
    fingerprint: String,
}

fn read_record(path: &Path) -> io::Result<Option<PauseRecord>> {
    let record = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = record.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o077 != 0
    {
        return Err(io::Error::other("Invalid ZRAM pause record."));
    }
    let mut bytes = Vec::new();
    record.take(1025).read_to_end(&mut bytes)?;
    if bytes.len() > 1024 {
        return Err(io::Error::other("Oversized ZRAM pause record."));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(io::Error::other)
}

fn write_record(path: &Path, record: &PauseRecord) -> io::Result<()> {
    let mut stage =
        tempfile::NamedTempFile::new_in(path.parent().expect("runtime state directory"))?;
    stage.write_all(&serde_json::to_vec(record).map_err(io::Error::other)?)?;
    stage.as_file().sync_all()?;
    stage.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

trait Control {
    fn unit_state(&self) -> io::Result<(String, bool)>;
    fn memory(&self) -> io::Result<(u64, u64)>;
    fn swap_use(&self) -> io::Result<Option<u64>>;
    fn transition(&self, start: bool, fingerprint: &str) -> io::Result<()>;
}

pub fn report_devices() -> io::Result<Vec<(String, Option<u64>)>> {
    let swaps = fs::read_to_string("/proc/swaps")?;
    let base = Path::new("/sys/devices/virtual/block");
    let mut devices = Vec::new();
    for n in 0..32 {
        let name = format!("zram{n}");
        if base.join(&name).join("comp_algorithm").is_file() {
            let used = used_swap(&swaps, &format!("/dev/{name}"))?;
            devices.push((name, used));
        }
    }
    Ok(devices)
}

fn used_swap(text: &str, expected: &str) -> io::Result<Option<u64>> {
    let mut rows = text.lines();
    if !rows.next().is_some_and(|line| line.starts_with("Filename")) {
        return Err(io::Error::other("Cannot verify /proc/swaps."));
    }
    let mut found = None;
    for row in rows {
        let row = row.split_ascii_whitespace().collect::<Vec<_>>();
        if row.first() != Some(&expected) {
            continue;
        }
        if row.len() != 5 || row[1] != "partition" || found.is_some() {
            return Err(io::Error::other("Unexpected ZRAM swap record."));
        }
        found = Some(row[3].parse::<u64>().map_err(io::Error::other)?);
    }
    Ok(found)
}

fn meminfo(text: &str) -> io::Result<(u64, u64)> {
    let field = |key: &str| {
        let Some(raw) = text.lines().find_map(|s| s.strip_prefix(key)) else {
            return Err(io::Error::other("Missing available-memory measurement."));
        };
        let words = raw.split_ascii_whitespace().collect::<Vec<_>>();
        match words.as_slice() {
            [size, "kB"] => size.parse::<u64>().map_err(io::Error::other),
            _ => Err(io::Error::other("Unexpected memory measurement.")),
        }
    };
    Ok((field("MemAvailable:")?, field("MemTotal:")?))
}

struct Systemd {
    conn: Connection,
    path: OwnedObjectPath,
    request: Request,
}

impl Systemd {
    fn get(request: &Request) -> io::Result<Self> {
        let conn = Builder::address("unix:path=/run/dbus/system_bus_socket")
            .map_err(io::Error::other)?
            .method_timeout(Duration::from_secs(75))
            .build()
            .map_err(io::Error::other)?;
        let manager = Proxy::new(&conn, SERVICE, "/org/freedesktop/systemd1", MANAGER)
            .map_err(io::Error::other)?;
        // GetUnit never loads or creates an arbitrary unit.
        let path: OwnedObjectPath = manager
            .call("GetUnit", &(request.unit(),))
            .map_err(io::Error::other)?;
        Ok(Self {
            conn: conn.clone(),
            path,
            request: request.clone(),
        })
    }

    fn proxy(&self, interface: &str) -> io::Result<Proxy<'_>> {
        zbus::blocking::proxy::Builder::<Proxy<'_>>::new(&self.conn)
            .destination(SERVICE)
            .map_err(io::Error::other)?
            .path(self.path.as_str())
            .map_err(io::Error::other)?
            .interface(interface.to_owned())
            .map_err(io::Error::other)?
            .cache_properties(CacheProperties::No)
            .build()
            .map_err(io::Error::other)
    }

    fn compatible(&self, unit: &Proxy<'_>) -> io::Result<String> {
        let id: String = unit.get_property("Id").map_err(io::Error::other)?;
        let load: String = unit.get_property("LoadState").map_err(io::Error::other)?;
        let fragment: String = unit
            .get_property("FragmentPath")
            .map_err(io::Error::other)?;
        let dropins: Vec<String> = unit.get_property("DropInPaths").map_err(io::Error::other)?;
        let requires: Vec<String> = unit.get_property("Requires").map_err(io::Error::other)?;
        let wants: Vec<String> = unit.get_property("Wants").map_err(io::Error::other)?;
        let conflicts: Vec<String> = unit.get_property("Conflicts").map_err(io::Error::other)?;
        let propagates: Vec<String> = unit
            .get_property("PropagatesStopTo")
            .map_err(io::Error::other)?;
        let dependents: Vec<String> = unit.get_property("ConsistsOf").map_err(io::Error::other)?;
        let bound_by: Vec<String> = unit.get_property("BoundBy").map_err(io::Error::other)?;
        let required_by: Vec<String> = unit.get_property("RequiredBy").map_err(io::Error::other)?;
        let (job, _): (u32, OwnedObjectPath) =
            unit.get_property("Job").map_err(io::Error::other)?;
        let swap = self.proxy("org.freedesktop.systemd1.Swap")?;
        let dev: String = swap.get_property("What").map_err(io::Error::other)?;
        let device = self.request.device();
        let path = Path::new(&fragment);
        let provenance = [
            "/run/systemd/generator",
            "/run/systemd/generator.early",
            "/run/systemd/generator.late",
        ];
        let expected_service = format!("systemd-zram-setup@{device}.service");
        let expected_device = format!("dev-{device}.device");
        if id != self.request.unit()
            || load != "loaded"
            || job != 0
            || dev != format!("/dev/{device}")
            || !path
                .parent()
                .is_some_and(|parent| provenance.iter().any(|p| Path::new(p) == parent))
            || path.file_name().is_none_or(|name| name != id.as_str())
            || !dropins.is_empty()
            || !wants.is_empty()
            || !requires.contains(&expected_service)
            || requires
                .iter()
                .any(|u| u != &expected_service && u != &expected_device)
            || conflicts.iter().any(|u| u != "umount.target")
            || !propagates.is_empty()
            || !dependents.is_empty()
            || !bound_by.is_empty()
            || required_by.iter().any(|u| u != "swap.target")
        {
            return Err(io::Error::other(
                "Only an idle, unmodified zram-generator swap unit is supported.",
            ));
        }
        let node = fs::symlink_metadata(&dev)?;
        let sys = PathBuf::from("/sys/devices/virtual/block").join(&device);
        if !node.file_type().is_block_device() || !sys.join("comp_algorithm").is_file() {
            return Err(io::Error::other("Device is not a real kernel ZRAM device."));
        }
        let id_number = fs::read_to_string(sys.join("dev"))?;
        let (major, minor) = id_number
            .trim()
            .split_once(':')
            .ok_or_else(|| io::Error::other("Cannot verify ZRAM device number."))?;
        if major.parse::<u32>().map_err(io::Error::other)? != libc::major(node.rdev())
            || minor.parse::<u32>().map_err(io::Error::other)? != libc::minor(node.rdev())
        {
            return Err(io::Error::other("ZRAM device identity changed."));
        }
        let fragment = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = fragment.metadata()?;
        if !meta.is_file() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "The generated ZRAM unit is not a protected system file.",
            ));
        }
        let mut contents = Vec::new();
        fragment.take(16385).read_to_end(&mut contents)?;
        if contents.len() > 16384
            || !contents.starts_with(b"# Automatically generated by zram-generator")
        {
            return Err(io::Error::other("Unrecognized ZRAM unit file."));
        }
        let mut hash = Sha256::new();
        hash.update(node.rdev().to_le_bytes());
        hash.update(contents);
        Ok(format!("{:x}", hash.finalize()))
    }
}

impl Control for Systemd {
    fn unit_state(&self) -> io::Result<(String, bool)> {
        let unit = self.proxy(UNIT)?;
        let fingerprint = self.compatible(&unit)?;
        let state: String = unit.get_property("ActiveState").map_err(io::Error::other)?;
        match state.as_str() {
            "active" => Ok((fingerprint, true)),
            "inactive" => Ok((fingerprint, false)),
            _ => Err(io::Error::other(
                "ZRAM unit is not in a stable active or inactive state.",
            )),
        }
    }

    fn memory(&self) -> io::Result<(u64, u64)> {
        meminfo(&fs::read_to_string("/proc/meminfo")?)
    }
    fn swap_use(&self) -> io::Result<Option<u64>> {
        used_swap(
            &fs::read_to_string("/proc/swaps")?,
            &format!("/dev/{}", self.request.device()),
        )
    }

    fn transition(&self, start: bool, fingerprint: &str) -> io::Result<()> {
        if self.unit_state()? != (fingerprint.to_owned(), !start) {
            return Err(io::Error::other(
                "ZRAM unit changed before submitting the system request.",
            ));
        }
        let manager = Proxy::new(&self.conn, SERVICE, "/org/freedesktop/systemd1", MANAGER)
            .map_err(io::Error::other)?;
        if !start {
            let (available, total) = self.memory()?;
            if total == 0 || available < MIN_MEM_KIB.max(total / 10) || self.swap_use()? != Some(0)
            {
                return Err(io::Error::other(
                    "ZRAM is now in use or memory pressure changed. Pause refused.",
                ));
            }
        }
        let job: Option<OwnedObjectPath> = manager
            .call_with_flags(
                if start { "StartUnit" } else { "StopUnit" },
                if start {
                    MethodFlags::AllowInteractiveAuth.into()
                } else {
                    Default::default()
                },
                &(self.request.unit(), "fail"),
            )
            .map_err(io::Error::other)?;
        if job.is_none() {
            return Err(io::Error::other("No systemd job returned."));
        }
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if self
                .unit_state()
                .is_ok_and(|s| s == (fingerprint.to_owned(), start))
                && self.swap_use().is_ok_and(|used| used.is_some() == start)
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(150));
        }
        Err(io::Error::other(
            "systemd job did not reach the expected ZRAM state. No further changes attempted.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Fake {
        fingerprint: RefCell<String>,
        active: Cell<bool>,
        used: Cell<u64>,
        available: Cell<u64>,
        calls: RefCell<Vec<bool>>,
        fail: Cell<bool>,
    }
    impl Fake {
        fn active() -> Self {
            Self {
                fingerprint: RefCell::new("unit-verified".into()),
                active: Cell::new(true),
                used: Cell::new(0),
                available: Cell::new(1024 * 1024),
                calls: RefCell::new(Vec::new()),
                fail: Cell::new(false),
            }
        }
    }
    impl Control for Fake {
        fn unit_state(&self) -> io::Result<(String, bool)> {
            Ok((self.fingerprint.borrow().clone(), self.active.get()))
        }
        fn memory(&self) -> io::Result<(u64, u64)> {
            Ok((self.available.get(), 8 * 1024 * 1024))
        }
        fn swap_use(&self) -> io::Result<Option<u64>> {
            Ok(self.active.get().then(|| self.used.get()))
        }
        fn transition(&self, start: bool, _: &str) -> io::Result<()> {
            self.calls.borrow_mut().push(start);
            if self.fail.get() {
                return Err(io::Error::other("permission denied"));
            }
            self.active.set(start);
            Ok(())
        }
    }

    #[test]
    fn used_zram_and_memory_pressure_fail_without_issuing_jobs() {
        let d = tempfile::tempdir().unwrap();
        let receipt = d.path().join("receipt.json");
        let fake = Fake::active();
        let pause = Request::parse("zram-pause", "zram0").unwrap();
        fake.used.set(1);
        assert!(pause.apply(&fake, &receipt).is_err());
        fake.used.set(0);
        fake.available.set(MIN_MEM_KIB - 1);
        assert!(pause.apply(&fake, &receipt).is_err());
        assert!(!receipt.exists());
        assert!(fake.calls.borrow().is_empty());
    }

    #[test]
    fn resume_checks_session_receipt_and_exact_unchanged_unit() {
        let d = tempfile::tempdir().unwrap();
        let receipt = d.path().join("receipt.json");
        let fake = Fake::active();
        let pause = Request::parse("zram-pause", "zram0").unwrap();
        let resume = Request::parse("zram-resume", "zram0").unwrap();
        assert!(resume.apply(&fake, &receipt).is_err());
        pause.apply(&fake, &receipt).unwrap();
        let unrelated = Request::parse("zram-resume", "zram1").unwrap();
        assert!(unrelated.apply(&fake, &receipt).is_err());
        fake.fingerprint.replace("changed-device".into());
        assert!(resume.apply(&fake, &receipt).is_err());
        fake.fingerprint.replace("unit-verified".into());
        resume.apply(&fake, &receipt).unwrap();
        assert!(!receipt.exists());
        assert_eq!(*fake.calls.borrow(), [false, true]);
    }

    #[test]
    fn failed_jobs_dont_trigger_fallback_and_kernel_reports_are_strict() {
        let d = tempfile::tempdir().unwrap();
        let receipt = d.path().join("receipt.json");
        let fake = Fake::active();
        fake.fail.set(true);
        assert!(
            Request::parse("zram-pause", "zram0")
                .unwrap()
                .apply(&fake, &receipt)
                .is_err()
        );
        assert_eq!(*fake.calls.borrow(), [false]);
        assert!(fake.active.get());
        for val in [
            "zram",
            "zram01",
            "zram32",
            "../zram0",
            "/dev/zram0",
            "dev-zram0.swap",
            "zram+1",
        ] {
            assert!(Request::parse("zram-pause", val).is_err());
        }
        let data = "Filename\tType\tSize\tUsed\tPriority\n/swapfile file 4096 100 -2\n/dev/zram0 partition 8192 0 100\n";
        assert_eq!(used_swap(data, "/dev/zram0").unwrap(), Some(0));
        assert_eq!(used_swap(data, "/dev/zram1").unwrap(), None);
        assert!(used_swap("unavailable", "/dev/zram0").is_err());
        assert_eq!(
            meminfo("MemTotal: 8388608 kB\nMemAvailable: 1024000 kB\n").unwrap(),
            (1024000, 8388608)
        );
    }
}
