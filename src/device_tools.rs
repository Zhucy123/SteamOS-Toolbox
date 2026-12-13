//! Capability-gated launch of the built-in Steam Deck calibration programs.
use crate::system::{self, DeviceFamily, HostOs};
use std::{
    env, fs, io,
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub enum Calibration {
    Thumbsticks,
    Triggers,
}

impl Calibration {
    pub fn parse(op: &str) -> Result<Self, &'static str> {
        match op {
            "deck-calibrate-sticks" => Ok(Self::Thumbsticks),
            "deck-calibrate-triggers" => Ok(Self::Triggers),
            _ => Err("Unknown controller calibration action."),
        }
    }

    fn program(self) -> &'static str {
        match self {
            Self::Thumbsticks => "/usr/bin/thumbstick_cal",
            Self::Triggers => "/usr/bin/trigger_cal",
        }
    }

    pub fn allowed_on(os: HostOs, family: DeviceFamily) -> bool {
        os == HostOs::SteamOs && family == DeviceFamily::SteamDeck
    }

    pub fn available(self) -> bool {
        self.available_on(&system::inspect())
    }

    pub fn available_on(self, info: &system::System) -> bool {
        Self::allowed_on(info.host_os, info.family)
            && trusted_program(Path::new(self.program())).is_ok()
            && trusted_program(Path::new("/usr/bin/konsole")).is_ok()
    }

    pub fn describe(self, en: bool) -> String {
        let name = match (self, en) {
            (Self::Thumbsticks, true) => "thumbstick",
            (Self::Triggers, true) => "trigger",
            (Self::Thumbsticks, false) => "摇杆",
            (Self::Triggers, false) => "扳机",
        };
        if en {
            format!(
                "Open Steam Deck’s built-in {name} calibration in Konsole. Follow the device prompts; calibration only updates if you finish the vendor workflow. No calibration is attempted on other hardware."
            )
        } else {
            format!(
                "在 Konsole 打开 Steam Deck 自带的{name}校准。请按设备提示操作；仅完成厂商流程后才会更新校准设置。其他设备不会执行。"
            )
        }
    }

    pub fn launch(self) -> io::Result<String> {
        if unsafe { libc::geteuid() } == 0 {
            return Err(io::Error::other(
                "Open calibration as a regular desktop user, not root.",
            ));
        }
        let info = system::inspect();
        if !Self::allowed_on(info.host_os, info.family) {
            return Err(io::Error::other(
                "This calibration tool requires a Steam Deck running SteamOS.",
            ));
        }
        if !["DISPLAY", "WAYLAND_DISPLAY"]
            .into_iter()
            .any(|v| env::var_os(v).is_some_and(|s| !s.is_empty()))
        {
            return Err(io::Error::other(
                "Open SteamOS Desktop Mode to use calibration.",
            ));
        }
        trusted_program(Path::new(self.program()))?;
        let mut command = Command::new("/usr/bin/konsole");
        trusted_program(Path::new("/usr/bin/konsole"))?;
        // Do not use a shell or interpolate arguments. The desktop handles the interactive steps.
        let mut child = command
            .args(["--separate", "--hold", "-e", self.program()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let end = Instant::now() + Duration::from_millis(500);
        loop {
            match child.try_wait()? {
                Some(status) => {
                    return Err(io::Error::other(format!(
                        "The calibration window exited before it could be verified: {status}."
                    )));
                }
                None if Instant::now() < end => thread::sleep(Duration::from_millis(20)),
                None => break,
            }
        }
        thread::spawn(move || {
            let _ = child.wait();
        });
        Ok("Calibration window opened. Follow the device prompts; completion is not verified by the Toolbox.".into())
    }
}

fn trusted_program(path: &Path) -> io::Result<()> {
    let real = path.canonicalize().map_err(|e| {
        io::Error::other(format!(
            "Built-in calibration component {} unavailable: {e}",
            path.display()
        ))
    })?;
    if !real.starts_with("/usr") {
        return Err(io::Error::other(
            "The program is not an installed system component.",
        ));
    }
    let file = fs::metadata(&real)?;
    if !file.is_file() || file.uid() != 0 || file.mode() & 0o022 != 0 || file.mode() & 0o111 == 0 {
        return Err(io::Error::other(
            "The calibration command is not a protected executable.",
        ));
    }
    for parent in real.ancestors().skip(1) {
        let m = fs::symlink_metadata(parent)?;
        if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "The calibration command has a writable parent directory.",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_valve_hardware_and_os_match_and_no_caller_supplied_command() {
        assert!(Calibration::allowed_on(
            HostOs::SteamOs,
            DeviceFamily::SteamDeck
        ));
        assert!(!Calibration::allowed_on(
            HostOs::SteamOs,
            DeviceFamily::Other
        ));
        assert!(!Calibration::allowed_on(
            HostOs::OtherLinux,
            DeviceFamily::SteamDeck
        ));
        assert_eq!(
            Calibration::parse("deck-calibrate-sticks")
                .unwrap()
                .program(),
            "/usr/bin/thumbstick_cal"
        );
        assert_eq!(
            Calibration::parse("deck-calibrate-triggers")
                .unwrap()
                .program(),
            "/usr/bin/trigger_cal"
        );
        assert!(Calibration::parse("sh").is_err());
        assert!(trusted_program(tempfile::NamedTempFile::new().unwrap().path()).is_err());
    }
}
