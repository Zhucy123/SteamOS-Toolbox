use std::{
    env, fs,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub language: Language,
    pub theme: Theme,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Chinese,
    English,
    System,
}

impl Language {
    pub fn id(self) -> &'static str {
        match self {
            Self::Chinese => "zh",
            Self::English => "en",
            Self::System => "system",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "zh" => Some(Self::Chinese),
            "en" => Some(Self::English),
            "system" => Some(Self::System),
            _ => None,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Chinese => 0,
            Self::English => 1,
            Self::System => 2,
        }
    }

    pub fn from_index(index: i32) -> Option<Self> {
        [Self::Chinese, Self::English, Self::System]
            .get(usize::try_from(index).ok()?)
            .copied()
    }

    pub fn english(self) -> bool {
        match self {
            Self::Chinese => false,
            Self::English => true,
            Self::System => resolve_system(
                ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"]
                    .into_iter()
                    .map(|name| env::var(name).unwrap_or_default()),
            ),
        }
    }
}

fn resolve_system(locales: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
    for raw in locales {
        let first = raw.as_ref().split(':').next().unwrap_or("").trim();
        if first.is_empty()
            || first.eq_ignore_ascii_case("C")
            || first.eq_ignore_ascii_case("POSIX")
        {
            continue;
        }
        return first.to_ascii_lowercase().starts_with("en");
    }
    false
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

pub struct ThemeStyle {
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub background: u32,
    pub title: u32,
    pub muted: u32,
    pub accent: u32,
    pub dark_controls: bool,
}

impl Theme {
    pub fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Dark),
            1 => Some(Self::Light),
            _ => None,
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    // Accept retired IDs only when reading a previous configuration. Keep
    // the original light/dark control scheme, always write the new ID.
    fn stored(id: &str) -> Option<Self> {
        match id {
            "bru" | "mat" | "comic" | "settings" => Some(Self::Light),
            "cyber" | "hc" | "neon" | "lea" | "holo" | "dock" | "metro" => Some(Self::Dark),
            _ => Self::from_id(id),
        }
    }

    pub fn all() -> impl Iterator<Item = Self> {
        [Self::Dark, Self::Light].into_iter()
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn style(self) -> ThemeStyle {
        match self {
            Self::Dark => ThemeStyle {
                label_zh: "深色",
                label_en: "Dark",
                background: 0x101720,
                title: 0xf5f8ff,
                muted: 0xa0b9cc,
                accent: 0x73d9d2,
                dark_controls: true,
            },
            Self::Light => ThemeStyle {
                label_zh: "浅色",
                label_en: "Light",
                background: 0xeef3f7,
                title: 0x142741,
                muted: 0x264965,
                accent: 0x095d5b,
                dark_controls: false,
            },
        }
    }
}

fn user_home() -> Option<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn config() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| user_home().map(|p| p.join(".config")))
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
        if let Some(language) = line.strip_prefix("language=").and_then(Language::from_id) {
            pref.language = language;
        } else if let Some(theme) = line.strip_prefix("appearance=").and_then(Theme::stored) {
            pref.theme = theme;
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
        pref.language.id(),
        pref.theme.id()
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

/// Explicitly import only the two recognized preferences from the old
/// application; never overwrite an existing new-format preferences file.
pub fn import_legacy(apply: bool) -> io::Result<Preferences> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0 {
        return Err(io::Error::other(
            "Import settings as a regular desktop user.",
        ));
    }
    let home = user_home().ok_or_else(|| io::Error::other("No absolute user home."))?;
    let source = home.join(".config/steamdeck_toolbox/config.json");
    let dest = config().ok_or_else(|| io::Error::other("No user configuration directory."))?;
    import_at(&source, &dest, uid, apply)
}

fn import_at(source: &Path, dest: &Path, uid: u32, apply: bool) -> io::Result<Preferences> {
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::other("Missing configuration parent."))?;
    match fs::symlink_metadata(dest) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => {
            return Err(io::Error::other(
                "New Toolbox preferences already exist; nothing was overwritten.",
            ));
        }
    }

    if !fs::symlink_metadata(source)?.is_file() || source.canonicalize()? != source {
        return Err(io::Error::other(
            "Expected a direct regular legacy settings file.",
        ));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(source)?;
    let metadata = file.metadata()?;
    const LIMIT: u64 = 16 * 1024;
    if !metadata.is_file()
        || metadata.len() > LIMIT
        || metadata.uid() != uid
        || metadata.mode() & 0o022 != 0
        || metadata.nlink() != 1
        || source.canonicalize()? != source
    {
        return Err(io::Error::other(
            "Expected a small regular settings file owned by you, not a link.",
        ));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other(
            "Legacy settings file exceeds its size limit.",
        ));
    }
    #[derive(serde::Deserialize)]
    struct Legacy {
        language: Option<String>,
        theme: Option<String>,
    }
    let previous: Legacy = serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::other("Legacy preferences JSON is invalid or ambiguous."))?;
    if previous.language.is_none() && previous.theme.is_none() {
        return Err(io::Error::other(
            "No recognized preferences in the legacy settings file.",
        ));
    }
    let language = Language::from_id(previous.language.as_deref().unwrap_or("zh"))
        .ok_or_else(|| io::Error::other("Unsupported legacy language."))?;
    let theme = match previous.theme.as_deref() {
        None | Some("system") => Theme::default(), // the legacy app also mapped system to dark
        Some(theme) => {
            Theme::stored(theme).ok_or_else(|| io::Error::other("Unsupported legacy theme."))?
        }
    };
    let pref = Preferences { language, theme };
    if !apply {
        return Ok(pref);
    }

    let trusted_dir = |path: &Path| -> io::Result<fs::File> {
        if path.canonicalize()? != path {
            return Err(io::Error::other(
                "Configuration directories must not be links.",
            ));
        }
        let dir = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        let m = dir.metadata()?;
        if m.uid() != uid || m.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "Configuration directory must be owned by you and not writable by others.",
            ));
        }
        Ok(dir)
    };
    let ancestor = parent
        .ancestors()
        .find(|path| fs::symlink_metadata(path).is_ok())
        .ok_or_else(|| io::Error::other("Missing configuration directory."))?;
    trusted_dir(ancestor)?;
    fs::create_dir_all(parent)?;
    let dir = trusted_dir(parent)?;
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let mut stage = tempfile::NamedTempFile::new_in(&pinned)?;
    writeln!(
        stage,
        "language={}\nappearance={}",
        pref.language.id(),
        pref.theme.id()
    )?;
    stage.as_file().sync_all()?;
    stage
        .persist_noclobber(
            pinned.join(
                dest.file_name()
                    .ok_or_else(|| io::Error::other("Missing preferences name."))?,
            ),
        )
        .map_err(|e| e.error)?;
    dir.sync_all()?;
    Ok(pref)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_without_config_and_roundtrips_user_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("new/preferences");
        assert_eq!(load(&path), Preferences::default());
        for theme in Theme::all() {
            let value = Preferences {
                language: Language::English,
                theme,
            };
            save(&path, value).unwrap();
            assert_eq!(load(&path), value);
            assert_eq!(Theme::from_index(theme.index()), Some(theme));
        }
        fs::write(
            &path,
            "language=en\nappearance=light\nappearance=../invalid\n",
        )
        .unwrap();
        assert_eq!(load(&path).theme, Theme::from_id("light").unwrap());
        fs::write(&path, "language=zh\nappearance=unknown\n").unwrap();
        assert_eq!(load(&path), Preferences::default());
        save(&path, Preferences::default()).unwrap();
        assert_eq!(load(&path), Preferences::default());
    }

    #[test]
    fn retired_themes_are_mapped_only_on_read_and_preserve_language() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences");
        for (ids, theme) in [
            ("bru mat comic settings", Theme::Light),
            ("cyber hc neon lea holo dock metro", Theme::Dark),
        ] {
            for id in ids.split_whitespace() {
                assert!(Theme::from_id(id).is_none());
                fs::write(&path, format!("language=en\nappearance={id}\n")).unwrap();
                let prefs = load(&path);
                assert_eq!(
                    prefs,
                    Preferences {
                        language: Language::English,
                        theme
                    }
                );
                save(&path, prefs).unwrap();
                assert_eq!(
                    fs::read_to_string(&path).unwrap(),
                    format!("language=en\nappearance={}\n", theme.id())
                );
            }
        }
    }

    #[test]
    fn legacy_import_preserves_system_language_and_refuses_overwrite() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("config.json");
        let dest = fixture.path().join("xdg/steamos-toolbox/preferences");
        let old = br#"{"language":"system","theme":"metro","unrelated":"ignored"}"#;
        fs::write(&source, old).unwrap();
        let uid = unsafe { libc::geteuid() };
        let preview = import_at(&source, &dest, uid, false).unwrap();
        assert_eq!(preview.language, Language::System);
        assert_eq!(preview.theme.id(), "dark");
        assert!(!fixture.path().join("xdg").exists());
        assert_eq!(import_at(&source, &dest, uid, true).unwrap(), preview);
        assert_eq!(fs::read(&source).unwrap(), old);
        assert_eq!(
            fs::read_to_string(&dest).unwrap(),
            "language=system\nappearance=dark\n"
        );
        assert_eq!(load(&dest), preview);
        assert!(import_at(&source, &dest, uid, true).is_err());
        fs::remove_file(&dest).unwrap();
        fs::write(&source, br#"{"language":"en","language":"zh"}"#).unwrap();
        assert!(import_at(&source, &dest, uid, true).is_err());
        fs::write(&source, br#"{"theme":"system"}"#).unwrap();
        assert_eq!(
            import_at(&source, &dest, uid, false).unwrap().theme.id(),
            "dark"
        );
        fs::write(&source, br#"{"theme":"foreign"}"#).unwrap();
        assert!(import_at(&source, &dest, uid, true).is_err());
        assert!(!dest.exists());
        fs::remove_file(&source).unwrap();
        let alias_target = fixture.path().join("elsewhere.json");
        fs::write(&alias_target, br#"{"language":"en"}"#).unwrap();
        std::os::unix::fs::symlink(&alias_target, &source).unwrap();
        assert!(import_at(&source, &dest, uid, true).is_err());
    }

    #[test]
    fn system_language_matches_the_legacy_locale_precedence() {
        assert!(resolve_system(["", "C", "en_US.UTF-8", "zh_CN"]));
        assert!(resolve_system(["en-GB:zh_CN", "zh_CN"]));
        assert!(!resolve_system(["ja_JP.UTF-8", "en_US"]));
        assert!(!resolve_system(["C", "POSIX", "", ""]));
        assert!(!resolve_system(["zh_CN", "en_US"]));
    }

    #[test]
    fn stable_themes_have_unique_ids_and_readable_text_colors() {
        use std::collections::HashSet;
        fn luminance(rgb: u32) -> f64 {
            let channel = |shift: u32| {
                let value = f64::from((rgb >> shift) & 255) / 255.0;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }
        let mut ids = HashSet::new();
        let mut backgrounds = HashSet::new();
        assert_eq!(Theme::default().id(), "dark");
        assert!(Theme::from_index(-1).is_none());
        assert!(Theme::from_index(i32::MAX).is_none());
        for theme in Theme::all() {
            assert!(ids.insert(theme.id()));
            let style = theme.style();
            assert!(backgrounds.insert(style.background));
            let background = luminance(style.background);
            for text in [style.title, style.muted, style.accent] {
                let text = luminance(text);
                let contrast = (background.max(text) + 0.05) / (background.min(text) + 0.05);
                assert!(contrast >= 4.5, "Theme {}: contrast {contrast}", theme.id());
            }
        }
        assert_eq!(ids, HashSet::from(["dark", "light"]));
        assert_eq!(Theme::from_index(2), None);
    }
}
