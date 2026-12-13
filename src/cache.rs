use std::{
    collections::BTreeSet,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    Open,
    Close,
}

fn tokenize(input: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = input.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => tokens.push(Token::Open),
            '}' => tokens.push(Token::Close),
            '/' if chars.peek() == Some(&'/') => {
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            '"' => {
                let mut word = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' if matches!(chars.peek(), Some('"' | '\\')) => {
                            word.push(chars.next()?)
                        }
                        ch => word.push(ch),
                    }
                }
                tokens.push(Token::Word(word));
            }
            ch if ch.is_whitespace() => {}
            _ => return None,
        }
    }
    Some(tokens)
}

fn library_paths(text: &str) -> Option<Vec<PathBuf>> {
    use Token::{Close, Open, Word};
    let tokens = tokenize(text)?;
    let [Word(root), Open, tail @ ..] = tokens.as_slice() else {
        return None;
    };
    if !root.eq_ignore_ascii_case("libraryfolders") {
        return None;
    }
    let mut paths = Vec::new();
    let mut i = 0;
    let mut depth = 1u32;
    let mut in_library = false;
    while let Some(token) = tail.get(i) {
        match token {
            Close => {
                depth = depth.checked_sub(1)?;
                if depth == 1 {
                    in_library = false;
                }
                if depth == 0 {
                    return (i + 1 == tail.len()).then_some(paths);
                }
                i += 1;
            }
            Word(key) => {
                let numbered = !key.is_empty() && key.bytes().all(|c| c.is_ascii_digit());
                match tail.get(i + 1)? {
                    Open => {
                        if depth == 1 {
                            in_library = numbered;
                        }
                        depth = depth.checked_add(1)?;
                    }
                    Word(value)
                        if (depth == 1 && numbered)
                            || (depth == 2 && in_library && key.eq_ignore_ascii_case("path")) =>
                    {
                        let path = PathBuf::from(value);
                        if path.is_absolute() {
                            paths.push(path);
                        }
                    }
                    Word(_) => {}
                    Close => return None,
                }
                i += 2;
            }
            Open => return None,
        }
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub skipped: usize,
}

pub(crate) fn tree_size(root: &Path) -> Size {
    tree_size_until(root, || false)
}

/// A stopped scan returns a lower bound, never a falsely complete size.
pub(crate) fn tree_size_until(root: &Path, stopped: impl Fn() -> bool) -> Size {
    let mut result = Size::default();
    match fs::symlink_metadata(root) {
        Ok(meta) if meta.is_dir() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return result,
        _ => {
            result.skipped += 1;
            return result;
        }
    }
    let mut dirs = vec![root.to_owned()];
    'walk: while let Some(dir) = dirs.pop() {
        if stopped() {
            result.skipped += 1;
            break;
        }
        // Refuse to follow symlinks, including cache roots and nested entries.
        if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
            result.skipped += 1;
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            result.skipped += 1;
            continue;
        };
        for entry in entries {
            if stopped() {
                result.skipped += 1;
                break 'walk;
            }
            let Ok(entry) = entry else {
                result.skipped += 1;
                continue;
            };
            match entry.file_type() {
                Ok(t) if t.is_dir() => dirs.push(entry.path()),
                Ok(t) if t.is_file() => match fs::symlink_metadata(entry.path()) {
                    Ok(m) if m.is_file() => result.bytes = result.bytes.saturating_add(m.len()),
                    _ => result.skipped += 1,
                },
                _ => result.skipped += 1,
            }
        }
    }
    result
}

#[derive(Debug)]
pub struct Library {
    pub steamapps: PathBuf,
    pub shaders: Size,
    pub compat: Size,
}

#[derive(Debug, Default)]
pub struct Report {
    pub libraries: Vec<Library>,
    pub undiscoverable: usize,
}

fn discover(bases: impl IntoIterator<Item = PathBuf>) -> (BTreeSet<PathBuf>, usize) {
    let mut roots = BTreeSet::new();
    let mut missing = 0;
    let mut visited_vdf = BTreeSet::new();
    for base in bases {
        let candidate = base.join("steamapps");
        if let Ok(real) = candidate.canonicalize()
            && real.is_dir()
        {
            roots.insert(real);
        }
        let vdf = candidate.join("libraryfolders.vdf");
        let Ok(vdf) = vdf.canonicalize() else {
            continue;
        };
        if !visited_vdf.insert(vdf.clone()) {
            continue;
        }
        // Malformed/unreadable library files must not hide other working roots.
        let paths = fs::File::open(vdf).ok().and_then(|file| {
            let mut text = String::new();
            file.take(8 * 1024 * 1024 + 1)
                .read_to_string(&mut text)
                .ok()?;
            (text.len() <= 8 * 1024 * 1024)
                .then(|| library_paths(&text))
                .flatten()
        });
        let Some(paths) = paths else {
            missing += 1;
            continue;
        };
        for path in paths {
            match path.join("steamapps").canonicalize() {
                Ok(real) if real.is_dir() => {
                    roots.insert(real);
                }
                _ => missing += 1,
            }
        }
    }
    (roots, missing)
}

pub fn libraries() -> (BTreeSet<PathBuf>, usize) {
    let Some(home) = env::var_os("HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
    else {
        return (BTreeSet::new(), 0);
    };
    let steam = [
        ".local/share/Steam",
        ".steam/steam",
        ".steam/root",
        ".var/app/com.valvesoftware.Steam/data/Steam",
    ];
    discover(steam.into_iter().map(|p| home.join(p)))
}

/// Steam's local records, not account ownership or package provenance.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Lossless {
    pub registered: usize,
    pub fully_installed: usize,
    pub dll_present: usize,
}

#[derive(Default)]
struct Manifest {
    id: Option<String>,
    flags: Option<String>,
    directory: Option<String>,
    name: Option<String>,
}

fn parse_manifest(text: &str) -> Option<Manifest> {
    let tokens = tokenize(text)?;
    let mut iter = tokens.into_iter();
    if iter.next()? != Token::Word("AppState".into()) || iter.next()? != Token::Open {
        return None;
    }
    let mut record = Manifest::default();
    loop {
        let key = match iter.next()? {
            Token::Close if iter.next().is_none() => break,
            Token::Word(word) => word,
            _ => return None,
        };
        match iter.next()? {
            Token::Word(value) => {
                let slot = match key.to_ascii_lowercase().as_str() {
                    "appid" => &mut record.id,
                    "stateflags" => &mut record.flags,
                    "installdir" => &mut record.directory,
                    "name" => &mut record.name,
                    _ => continue,
                };
                if slot.replace(value).is_some() {
                    return None;
                }
            }
            Token::Open
                if !["appid", "stateflags", "installdir", "name"]
                    .iter()
                    .any(|k| key.eq_ignore_ascii_case(k)) =>
            {
                let mut depth = 1;
                while depth != 0 {
                    match iter.next()? {
                        Token::Open => depth += 1,
                        Token::Close => depth -= 1,
                        _ => {}
                    }
                }
            }
            _ => return None,
        }
    }
    Some(record)
}

/// Display only. The operation target always comes from the library and numeric ID.
pub fn game_title(library: &Path, id: u32) -> Option<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(library.join(format!("appmanifest_{id}.acf")))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 65536 {
        return None;
    }
    let mut text = String::new();
    file.take(65537).read_to_string(&mut text).ok()?;
    if text.len() > 65536 {
        return None;
    }
    let record = parse_manifest(&text)?;
    if record.id? != id.to_string() {
        return None;
    }
    let name = record.name?;
    let name = name.trim();
    (!name.is_empty()
        && name.len() <= 256
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }))
    .then(|| name.to_owned())
}

fn app_state(text: &str) -> Option<(u32, String)> {
    let Manifest {
        id: app,
        flags,
        directory,
        ..
    } = parse_manifest(text)?;
    if app.as_deref()? != "993090" {
        return None;
    }
    let flags = flags?.parse().ok()?;
    let name = directory?;
    if name.is_empty()
        || name.len() > 160
        || matches!(name.as_str(), "." | "..")
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return None;
    }
    Some((flags, name))
}

fn inspect_lossless(paths: impl IntoIterator<Item = PathBuf>) -> Lossless {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let open = |path: &Path| {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    };
    let mut result = Lossless::default();
    for apps in paths {
        let Ok(manifest) = open(&apps.join("appmanifest_993090.acf")) else {
            continue;
        };
        if !manifest
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 65536)
        {
            continue;
        }
        let mut data = String::new();
        if manifest.take(65537).read_to_string(&mut data).is_err() || data.len() > 65536 {
            continue;
        }
        let Some((flags, name)) = app_state(&data) else {
            continue;
        };
        result.registered += 1;
        let install = apps.join("common").join(name);
        if flags != 4 || !install.canonicalize().is_ok_and(|p| p == install) || !install.is_dir() {
            continue;
        }
        result.fully_installed += 1;
        if let Ok(mut f) = open(&install.join("Lossless.dll"))
            && f.metadata()
                .is_ok_and(|m| m.is_file() && (64..=128 * 1024 * 1024).contains(&m.len()))
        {
            let mut header = [0; 2];
            if f.read_exact(&mut header).is_ok() && &header == b"MZ" {
                result.dll_present += 1;
            }
        }
    }
    result
}

pub fn lossless_scaling() -> Lossless {
    inspect_lossless(libraries().0)
}

pub fn scan() -> Report {
    let (paths, undiscoverable) = libraries();
    let libraries = paths
        .into_iter()
        .map(|steamapps| Library {
            shaders: tree_size(&steamapps.join("shadercache")),
            compat: tree_size(&steamapps.join("compatdata")),
            steamapps,
        })
        .collect();
    Report {
        libraries,
        undiscoverable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_size_walk_stops_inside_a_directory() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..5 {
            fs::write(tmp.path().join(i.to_string()), b"123").unwrap();
        }
        let polls = std::cell::Cell::new(0);
        let result = tree_size_until(tmp.path(), || {
            polls.set(polls.get() + 1);
            polls.get() > 2
        });
        assert_eq!((result.bytes, result.skipped), (3, 1));
        assert_eq!(tree_size(tmp.path()).bytes, 15);
    }

    #[test]
    fn titles_are_display_only_and_must_match_the_library_record() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("appmanifest_7.acf");
        let data =
            r#""AppState" { "appid" "7" "name" "七号 Game" "UserConfig" { "name" "Ignored" } }"#;
        fs::write(&file, data).unwrap();
        assert_eq!(game_title(temp.path(), 7).as_deref(), Some("七号 Game"));
        fs::write(&file, data.replace("7", "8")).unwrap();
        assert_eq!(game_title(temp.path(), 7), None);
        std::os::unix::fs::symlink(file, temp.path().join("appmanifest_8.acf")).unwrap();
        assert_eq!(game_title(temp.path(), 8), None);
    }

    #[test]
    fn lossless_inventory_uses_the_exact_steam_record_and_no_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let apps = temp.path().join("steamapps");
        let data = apps.join("common/Lossless Scaling");
        fs::create_dir_all(&data).unwrap();
        let record = apps.join("appmanifest_993090.acf");
        let content = r#""AppState" {
            "appid" "993090"
            "StateFlags" "4"
            "installdir" "Lossless Scaling"
            "InstalledDepots" { "example" { "appid" "1" } }
        }"#;
        let status = || inspect_lossless([apps.clone()]);
        let baseline = Lossless {
            registered: 1,
            fully_installed: 1,
            dll_present: 0,
        };
        assert_eq!(status(), Lossless::default());
        fs::write(&record, content).unwrap();
        assert_eq!(status(), baseline);
        let dll = data.join("Lossless.dll");
        let mut body = [0; 128];
        body[..2].copy_from_slice(b"MZ");
        fs::write(&dll, body).unwrap();
        assert_eq!(status().dll_present, 1);
        fs::remove_file(&dll).unwrap();
        std::os::unix::fs::symlink(&record, &dll).unwrap();
        assert_eq!(status(), baseline);
        fs::write(&record, content.replace("993090", "0")).unwrap();
        assert_eq!(status(), Lossless::default());
        fs::write(&record, content.replace("Lossless Scaling", "../outside")).unwrap();
        assert_eq!(status(), Lossless::default());
        fs::write(&record, content.replace(r#""4""#, r#""6""#)).unwrap();
        assert_eq!(
            status(),
            Lossless {
                registered: 1,
                ..Lossless::default()
            }
        );
    }

    #[test]
    fn supports_current_legacy_and_escaped_paths_without_reading_app_ids() {
        let vdf = r#"// comment
        "libraryfolders" {
            "0" { "path" "/home/deck/.local/share/Steam" "apps" { "path" "/ignore" } }
            "1" "/run/media/deck/Card A"
            "2" { "path" "/run/media/deck/A \"quoted\"" }
        }"#;
        assert_eq!(
            library_paths(vdf).unwrap(),
            [
                PathBuf::from("/home/deck/.local/share/Steam"),
                PathBuf::from("/run/media/deck/Card A"),
                PathBuf::from("/run/media/deck/A \"quoted\""),
            ]
        );
        assert!(library_paths(r#""libraryfolders" { "1" "/card""#).is_none());
    }
    #[test]
    fn counts_files_skips_symlinks_and_deduplicates_library_aliases() {
        use std::os::unix::fs::symlink;
        let tmp = env::temp_dir().join(format!(
            "toolbox-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&tmp).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(tmp.clone());
        let steam = tmp.join("Steam");
        let cache = steam.join("steamapps/shadercache");
        fs::create_dir_all(cache.join("42")).unwrap();
        fs::write(cache.join("42/data"), b"12345").unwrap();
        fs::write(tmp.join("outside"), b"not in the cache").unwrap();
        symlink(tmp.join("outside"), cache.join("skip")).unwrap();
        symlink(&cache, cache.join("cycle")).unwrap();
        symlink(&steam, tmp.join("alias")).unwrap();
        let (roots, missing) = discover([steam, tmp.join("alias")]);
        assert_eq!(missing, 0);
        assert_eq!(roots.len(), 1);
        assert_eq!(
            tree_size(&cache),
            Size {
                bytes: 5,
                skipped: 2
            }
        );
        assert_eq!(tree_size(&cache.join("uninstalled")), Size::default());
    }
}
