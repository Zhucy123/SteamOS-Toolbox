use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub english: bool,
    pub light: bool,
}

fn config() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".config"))
        })
        .map(|p| p.join("steamos-toolbox/preferences"))
}

fn load(path: &Path) -> Preferences {
    let mut s = String::new();
    if fs::File::open(path)
        .and_then(|f| f.take(4096).read_to_string(&mut s))
        .is_err()
    {
        return Preferences::default();
    }
    let mut pref = Preferences::default();
    for line in s.lines() {
        match line {
            "language=en" => pref.english = true,
            "language=zh" => pref.english = false,
            "appearance=light" => pref.light = true,
            "appearance=dark" => pref.light = false,
            _ => {}
        }
    }
    pref
}

fn save(path: &Path, pref: Preferences) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or(io::Error::other("Missing config directory."))?;
    fs::create_dir_all(parent)?;
    let mut stage = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(
        stage,
        "language={}\nappearance={}",
        if pref.english { "en" } else { "zh" },
        if pref.light { "light" } else { "dark" }
    )?;
    stage.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn read() -> Preferences {
    config().map_or(Preferences::default(), |p| load(&p))
}

pub fn write(pref: Preferences) -> io::Result<()> {
    save(
        &config().ok_or(io::Error::other("No user configuration directory."))?,
        pref,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_without_config_and_roundtrips_user_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("new/preferences");
        assert_eq!(load(&path), Preferences::default());
        let value = Preferences {
            english: true,
            light: true,
        };
        save(&path, value).unwrap();
        assert_eq!(load(&path), value);
        save(&path, Preferences::default()).unwrap();
        assert_eq!(load(&path), Preferences::default());
    }
}
