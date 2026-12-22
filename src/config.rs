//! Settings come from, in order of priority: command-line flags, the TOML
//! config file, then built-in defaults.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SEARCH_LIMIT: usize = 30;
pub const DEFAULT_PRELOAD: usize = 1;
pub const DEFAULT_QUALITY: &str = "720p";
pub const DEFAULT_THEME: &str = "Slate";

/// The user's home directory: $HOME, or %USERPROFILE% on Windows.
pub fn home_dir() -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .find(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// ~/.config/crabtube/crabtube.toml, or %APPDATA%\crabtube\crabtube.toml on Windows.
pub fn default_config_path() -> PathBuf {
    if cfg!(windows)
        && let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty())
    {
        return PathBuf::from(appdata).join("crabtube").join("crabtube.toml");
    }
    home_dir()
        .unwrap_or_default()
        .join(".config")
        .join("crabtube")
        .join("crabtube.toml")
}

/// ~/Videos/CrabTube (%USERPROFILE%\Videos\CrabTube on Windows).
pub fn default_downloads_path() -> String {
    home_dir()
        .unwrap_or_default()
        .join("Videos")
        .join("CrabTube")
        .to_string_lossy()
        .into_owned()
}

/// The config file as written on disk. Every key is optional.
#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct FileConfig {
    pub search_limit: Option<usize>,
    pub preload: Option<usize>,
    pub quality: Option<String>,
    pub downloads_path: Option<String>,
    pub theme: Option<String>,
    pub fullscreen: Option<bool>,
    pub modern_controls: Option<bool>,
    pub ipv4: Option<bool>,
    pub history: Option<bool>,
    pub sponsorblock: Option<bool>,
    pub sponsorblock_categories: Option<Vec<String>>,
}

/// The resolved settings the app runs with.
#[derive(Debug, Clone)]
pub struct Settings {
    pub config_path: PathBuf,
    pub search_limit: usize,
    /// How many search results to have ready to play.
    pub preload: usize,
    pub quality: String,
    pub downloads_path: String,
    pub theme: String,
    pub fullscreen: bool,
    /// ModernZ in the video player, rather than mpv's own controls.
    pub modern_controls: bool,
    /// Reach YouTube over IPv4 only.
    pub ipv4: bool,
    /// Remember what was watched, and how far.
    pub history: bool,
    pub sponsorblock: bool,
    pub sponsorblock_categories: Vec<String>,
}

/// Reads the config file. A missing file is not an error.
pub fn load(path: &Path) -> Result<FileConfig, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(FileConfig::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Writes the current settings back to the config file.
pub fn save(s: &Settings) -> Result<(), String> {
    if let Some(dir) = s.config_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let file = FileConfig {
        search_limit: Some(s.search_limit),
        // Not a choice made in Settings, so keep following the default.
        preload: (s.preload != DEFAULT_PRELOAD).then_some(s.preload),
        quality: Some(s.quality.clone()),
        downloads_path: Some(s.downloads_path.clone()),
        theme: Some(s.theme.clone()),
        fullscreen: Some(s.fullscreen),
        modern_controls: Some(s.modern_controls),
        ipv4: Some(s.ipv4),
        history: Some(s.history),
        sponsorblock: Some(s.sponsorblock),
        sponsorblock_categories: Some(s.sponsorblock_categories.clone()),
    };
    let text = toml::to_string(&file).map_err(|e| e.to_string())?;
    std::fs::write(&s.config_path, text).map_err(|e| e.to_string())
}

/// Accepts "<height>p" (720p, 1080p, ...) or "Audio".
pub fn validate_quality(s: &str) -> Result<String, String> {
    let ok = s == "Audio"
        || s.strip_suffix('p')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if ok {
        Ok(s.to_string())
    } else {
        Err(format!(
            "invalid quality {s:?}: use <height>p (e.g. 720p) or Audio"
        ))
    }
}

/// Expands $VAR and ${VAR} the way a shell would; unset variables become "".
/// On Windows, %VAR% is expanded too.
pub fn expand_env(s: &str) -> String {
    let expanded = expand_percent(s);
    let s: &str = &expanded;
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let (name, skip) = if let Some(inner) = after.strip_prefix('{') {
            match inner.find('}') {
                Some(end) => (&inner[..end], end + 2),
                None => ("", 0),
            }
        } else {
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            (&after[..end], end)
        };
        if name.is_empty() {
            out.push('$');
            rest = after;
        } else {
            out.push_str(&std::env::var(name).unwrap_or_default());
            rest = &after[skip..];
        }
    }
    out.push_str(rest);
    out
}

/// Expands %VAR% (Windows only); unknown names are left as they are.
fn expand_percent(s: &str) -> String {
    if !cfg!(windows) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%').map(|end| (&after[..end], end)) {
            Some((name, end)) if !name.is_empty() => match std::env::var(name) {
                Ok(v) => {
                    out.push_str(&v);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Expands $VARS (and %VARS% on Windows) and a leading ~.
pub fn expand_path(p: &str) -> PathBuf {
    let p = expand_env(p);
    let tilde = p == "~" || p.starts_with("~/") || (cfg!(windows) && p.starts_with("~\\"));
    if tilde && let Some(home) = home_dir() {
        return home.join(p[1..].trim_start_matches(['/', '\\']));
    }
    PathBuf::from(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_formats() {
        for ok in ["720p", "1080p", "Audio"] {
            assert!(validate_quality(ok).is_ok(), "{ok}");
        }
        for bad in ["p", "720", "hd", "72a0p", ""] {
            assert!(validate_quality(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn expands_env() {
        // SAFETY: tests touching this variable run in this test only.
        unsafe { std::env::set_var("CRABTUBE_TEST_VAR", "x") };
        assert_eq!(expand_env("/a/$CRABTUBE_TEST_VAR/b"), "/a/x/b");
        assert_eq!(expand_env("/a/${CRABTUBE_TEST_VAR}y"), "/a/xy");
        assert_eq!(expand_env("$CRABTUBE_UNSET_VAR/z"), "/z");
        assert_eq!(expand_env("a$"), "a$");
    }

    #[test]
    fn expands_tilde() {
        let home = home_dir().unwrap();
        assert_eq!(expand_path("~/Videos"), home.join("Videos"));
        assert_eq!(expand_path("~"), home);
        assert_eq!(expand_path("/abs/~x"), PathBuf::from("/abs/~x"));
    }

    #[test]
    fn default_paths_live_under_home() {
        let home = home_dir().unwrap();
        assert!(Path::new(&default_downloads_path()).starts_with(&home));
        if !cfg!(windows) {
            assert!(default_config_path().starts_with(&home));
        }
    }

    #[cfg(windows)]
    #[test]
    fn expands_percent_vars() {
        // SAFETY: tests touching this variable run in this test only.
        unsafe { std::env::set_var("CRABTUBE_PCT", "v") };
        assert_eq!(expand_env(r"C:\%CRABTUBE_PCT%\x"), r"C:\v\x");
        assert_eq!(expand_env("100% sure %NOPE_XYZ%"), "100% sure %NOPE_XYZ%");
    }

    #[test]
    fn config_round_trip() {
        let c: FileConfig = toml::from_str("search_limit = 5\ntheme = \"Nord\"").unwrap();
        assert_eq!(c.search_limit, Some(5));
        assert_eq!(c.theme.as_deref(), Some("Nord"));
        assert_eq!(c.quality, None);
    }
}
