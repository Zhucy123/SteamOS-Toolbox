//! Translate only allowlisted menu preferences onto a new pinned tree.
//! No executable settings, boot timeout, drivers, or custom entries are carried.
use super::release::VM_CONFIG;
use plist::{Dictionary, Value};
use std::io;

fn bad() -> io::Error {
    io::Error::other(
        "Unsupported Clover menu preferences or noncanonical replacement configuration.",
    )
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Preferences {
    theme: Option<String>,
    volume: Option<String>,
    resolution: Option<String>,
}

fn read_dictionary(xml: &[u8]) -> io::Result<Dictionary> {
    let text = std::str::from_utf8(xml).map_err(io::Error::other)?;
    if text.matches("<dict").count() + text.matches("<array").count() > 128
        || text.contains("<!ENTITY")
        || text.contains("<![")
    {
        return Err(bad());
    }
    match Value::from_reader_xml(xml).map_err(io::Error::other)? {
        Value::Dictionary(root) => Ok(root),
        _ => Err(bad()),
    }
}

fn value(root: &Dictionary, section: &str, key: &str) -> io::Result<Option<String>> {
    let Some(section) = root.get(section) else {
        return Ok(None);
    };
    let dict = section.as_dictionary().ok_or_else(bad)?;
    dict.get(key)
        .map(|v| v.as_string().map(str::to_owned).ok_or_else(bad))
        .transpose()
}

impl Preferences {
    pub(super) fn read(xml: &[u8]) -> io::Result<Self> {
        Self::from_xml(xml, false)
    }

    pub(super) fn with_display(xml: &[u8]) -> io::Result<Self> {
        let prefs = Self::from_xml(xml, true)?;
        if prefs.resolution.is_none() {
            return Err(bad());
        }
        Ok(prefs)
    }

    fn from_xml(xml: &[u8], include_display: bool) -> io::Result<Self> {
        let root = read_dictionary(xml)?;
        let resolution = if include_display {
            value(&root, "GUI", "ScreenResolution")?
        } else {
            None
        };
        if resolution
            .as_deref()
            .is_some_and(|v| !super::RESOLUTIONS.contains(&v))
        {
            return Err(bad());
        }
        let theme = value(&root, "GUI", "Theme")?;
        if theme.as_ref().is_some_and(|name| {
            name.is_empty()
                || name.len() > 48
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_ -".contains(&b))
        }) {
            return Err(bad());
        }
        let volume = value(&root, "Boot", "DefaultVolume")?;
        if volume.as_ref().is_some_and(|name| {
            name.is_empty()
                || name.len() > 128
                || name.trim() != name
                || name.eq_ignore_ascii_case("LastBootedVolume")
                || !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._-&".contains(c))
        }) {
            return Err(bad());
        }
        if theme.is_none() && volume.is_none() && resolution.is_none() {
            return Err(bad());
        }
        Ok(Self {
            theme,
            volume,
            resolution,
        })
    }

    pub(super) fn render(&self, has_theme: impl FnOnce(&str) -> bool) -> io::Result<Vec<u8>> {
        let mut root = read_dictionary(VM_CONFIG)?;
        if let Some(theme) = self.theme.as_deref() {
            let path = format!("themes/{theme}/theme.plist");
            if !has_theme(&path) {
                return Err(io::Error::other(
                    "The original theme is not in the official Clover 5176 archive; nothing was staged.",
                ));
            }
            let gui = root
                .get_mut("GUI")
                .and_then(Value::as_dictionary_mut)
                .ok_or_else(bad)?;
            gui.insert("Theme".into(), Value::String(theme.into()));
            gui.insert("TextOnly".into(), Value::Boolean(false));
        }
        if let Some(resolution) = &self.resolution {
            let gui = root
                .get_mut("GUI")
                .and_then(Value::as_dictionary_mut)
                .ok_or_else(bad)?;
            gui.insert("ScreenResolution".into(), Value::String(resolution.clone()));
        }
        if let Some(volume) = self.volume.as_deref() {
            let boot = root
                .get_mut("Boot")
                .and_then(Value::as_dictionary_mut)
                .ok_or_else(bad)?;
            boot.insert("DefaultVolume".into(), Value::String(volume.into()));
        }
        let mut output = Vec::new();
        Value::Dictionary(root)
            .to_writer_xml(&mut output)
            .map_err(io::Error::other)?;
        Ok(output)
    }
}

pub(super) fn verify(xml: &[u8], exists: impl FnOnce(&str) -> bool) -> io::Result<()> {
    let exact = Preferences::from_xml(xml, true)?.render(exists)?;
    if exact.as_slice() != xml {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_requires_opt_in_and_exact_legacy_values() {
        let old = r#"<plist version="1.0"><dict><key>Boot</key><dict><key>Timeout</key><integer>1</integer><key>DefaultVolume</key><string>esp</string><key>DefaultLoader</key><string>custom.efi</string></dict><key>GUI</key><dict><key>Theme</key><string>embedded</string><key>ScreenResolution</key><string>1280x800</string></dict></dict></plist>"#;
        let default = Preferences::read(old.as_bytes())
            .unwrap()
            .render(|_| true)
            .unwrap();
        assert!(
            !std::str::from_utf8(&default)
                .unwrap()
                .contains("ScreenResolution")
        );
        assert!(Preferences::with_display(&default).is_err());
        for mode in super::super::RESOLUTIONS {
            let input = old.replace("1280x800", mode);
            let prefs = Preferences::with_display(input.as_bytes()).unwrap();
            let xml = prefs.render(|_| true).unwrap();
            verify(&xml, |_| true).unwrap();
            let out = std::str::from_utf8(&xml).unwrap();
            assert!(out.contains(mode) && out.contains("<integer>-1</integer>"));
            assert!(!out.contains("custom.efi"));
            assert!(verify(out.replace(mode, "1920x1080@60").as_bytes(), |_| true).is_err());
            assert!(
                verify(out.replace("<integer>-1", "<integer>1").as_bytes(), |_| {
                    true
                })
                .is_err()
            );
        }
        for bad in ["1280X800", "../other", " 1280x800", "640x400", ""] {
            assert!(Preferences::with_display(old.replace("1280x800", bad).as_bytes()).is_err());
        }
    }

    #[test]
    fn derives_only_the_official_theme_and_highlight_with_no_auto_boot() {
        let source = br#"<plist version="1.0"><dict>
        <key>Boot</key><dict><key>Timeout</key><integer>5</integer><key>DefaultVolume</key>
        <string>SteamOS &amp; Windows</string><key>DefaultLoader</key><string>other.efi</string></dict>
        <key>GUI</key><dict><key>Theme</key><string>embedded</string></dict>
        <key>Drivers</key><array><string>custom.efi</string></array></dict></plist>"#;
        let pick = Preferences::read(source).unwrap();
        assert!(pick.render(|_| false).is_err());
        let exists = |p: &str| p == "themes/embedded/theme.plist";
        let xml = pick.render(exists).unwrap();
        verify(&xml, exists).unwrap();
        let out = std::str::from_utf8(&xml).unwrap();
        assert!(out.contains("<integer>-1</integer>") && out.contains("SteamOS &amp; Windows"));
        assert!(!out.contains("DefaultLoader") && !out.contains("custom.efi"));
        assert!(
            verify(
                out.replace("<integer>-1</integer>", "<integer>0</integer>")
                    .as_bytes(),
                exists
            )
            .is_err()
        );
        assert!(Preferences::read(out.replace("embedded", "../custom").as_bytes()).is_err());
    }
}
