//! Settings come from, in order of priority: command-line flags, the TOML
//! config file, then built-in defaults.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SEARCH_LIMIT: usize = 30;
pub const DEFAULT_QUALITY: &str = "720p";
pub const DEFAULT_THEME: &str = "Slate";
pub const DEFAULT_CONFIG_PATH: &str = "$HOME/.config/crabtube/crabtube.toml";
pub const DEFAULT_DOWNLOADS_PATH: &str = "$HOME/Videos/CrabTube";

/// The config file as written on disk. Every key is optional.
#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct FileConfig {
    pub search_limit: Option<usize>,
    pub quality: Option<String>,
    pub downloads_path: Option<String>,
    pub theme: Option<String>,
    pub fullscreen: Option<bool>,
}

/// The resolved settings the app runs with.
#[derive(Debug, Clone)]
pub struct Settings {
    pub config_path: PathBuf,
    pub search_limit: usize,
    pub quality: String,
    pub downloads_path: String,
    pub theme: String,
    pub fullscreen: bool,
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
        quality: Some(s.quality.clone()),
        downloads_path: Some(s.downloads_path.clone()),
        theme: Some(s.theme.clone()),
        fullscreen: Some(s.fullscreen),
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
pub fn expand_env(s: &str) -> String {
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

/// Expands $VARS and a leading ~.
pub fn expand_path(p: &str) -> PathBuf {
    let p = expand_env(p);
    if (p == "~" || p.starts_with("~/"))
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(p.trim_start_matches('~').trim_start_matches('/'));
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
    fn config_round_trip() {
        let c: FileConfig = toml::from_str("search_limit = 5\ntheme = \"Nord\"").unwrap();
        assert_eq!(c.search_limit, Some(5));
        assert_eq!(c.theme.as_deref(), Some("Nord"));
        assert_eq!(c.quality, None);
    }
}
