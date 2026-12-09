//! Reversible shader cache maintenance. Never touches compatdata or saved games.
use crate::{cache, safe_fs};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const BACKUPS: &str = ".steamos-toolbox-shader-backups";

#[derive(Debug, Clone)]
pub struct ShaderTarget {
    library: PathBuf,
    app_id: u32,
}

impl ShaderTarget {
    pub fn parse(target: &str) -> Result<Self, &'static str> {
        let Some((id, raw)) = target.split_once('@') else {
            return Err("Use APP_ID@/absolute/path/to/steamapps.");
        };
        let app_id = id
            .parse::<u32>()
            .ok()
            .filter(|id| *id != 0)
            .ok_or("Invalid numeric Steam app ID.")?;
        if app_id.to_string() != id {
            return Err("Use a plain numeric Steam app ID.");
        }
        let library = PathBuf::from(raw);
        if !library.is_absolute() || library.file_name().is_none_or(|name| name != "steamapps") {
            return Err("Choose a discovered absolute steamapps path.");
        }
        Ok(Self { library, app_id })
    }

    pub fn show(&self) -> String {
        format!("{}@{}", self.app_id, self.library.display())
    }

    pub fn execute(&self, restore: bool) -> io::Result<PathBuf> {
        let candidate = self.library.canonicalize()?;
        if candidate != self.library || !cache::libraries().0.contains(&candidate) {
            return Err(io::Error::other(
                "Choose a canonical steamapps path from the Steam caches report.",
            ));
        }
        safe_fs::require_steam_closed()?;
        move_shader(&candidate, self.app_id, restore)
    }
}

fn real_dir(path: &Path) -> io::Result<fs::Metadata> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_dir() {
        return Err(io::Error::other(
            "Expected a real directory, not a symbolic link.",
        ));
    }
    Ok(info)
}

fn move_shader(library: &Path, id: u32, restore: bool) -> io::Result<PathBuf> {
    let shaders = library.join("shadercache");
    let backups = library.join(BACKUPS);
    let lib = real_dir(library)?;
    if real_dir(&shaders)?.dev() != lib.dev() {
        return Err(io::Error::other(
            "The shader directory is on another filesystem.",
        ));
    }
    if !restore {
        match fs::create_dir(&backups) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let backup = real_dir(&backups)?;
    if backup.dev() != lib.dev() {
        return Err(io::Error::other(
            "The backup directory is on another filesystem.",
        ));
    }
    let (active, backup) = (shaders.join(id.to_string()), backups.join(id.to_string()));
    let (source, destination) = if restore {
        (backup, active)
    } else {
        (active, backup)
    };
    let source_info = real_dir(&source)?;
    if source_info.dev() != lib.dev() {
        return Err(io::Error::other(
            "The selected directory is on another filesystem.",
        ));
    }
    safe_fs::rename_new(&source, &destination)?;
    if !real_dir(&destination)
        .is_ok_and(|m| m.dev() == source_info.dev() && m.ino() == source_info.ino())
    {
        return Err(io::Error::other(
            "The moved entry changed concurrently. Inspect the Steam library before retrying.",
        ));
    }
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn backs_up_and_restores_exactly_one_shader_cache_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        let cache = lib.join("shadercache/17");
        let saves = lib.join("compatdata/17");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&saves).unwrap();
        fs::write(saves.join("save"), "preserve").unwrap();
        fs::write(cache.join("blob"), "cached").unwrap();
        let backup = move_shader(&lib, 17, false).unwrap();
        assert_eq!(fs::read_to_string(backup.join("blob")).unwrap(), "cached");
        assert!(!cache.exists());
        fs::create_dir(&cache).unwrap();
        assert!(move_shader(&lib, 17, true).is_err());
        fs::remove_dir(&cache).unwrap();
        assert_eq!(move_shader(&lib, 17, true).unwrap(), cache);
        assert_eq!(fs::read_to_string(saves.join("save")).unwrap(), "preserve");
    }

    #[test]
    fn refuses_symlinked_shader_or_backup_and_invalid_ids() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("steamapps");
        fs::create_dir_all(lib.join("shadercache")).unwrap();
        fs::create_dir(dir.path().join("other")).unwrap();
        symlink(dir.path().join("other"), lib.join("shadercache/17")).unwrap();
        assert!(move_shader(&lib, 17, false).is_err());
        assert!(ShaderTarget::parse("../x@/sd/steamapps").is_err());
        assert!(ShaderTarget::parse("17@/sd/steamapps").is_ok());
        fs::remove_dir(lib.join(BACKUPS)).unwrap();
        symlink(dir.path().join("other"), lib.join(BACKUPS)).unwrap();
        assert!(move_shader(&lib, 17, false).is_err());
    }
}
