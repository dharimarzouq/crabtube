//! The video player's on-screen controls: ModernZ, tinted to the theme.
//!
//! It is loaded only for the mpv windows CrabTube opens, so the user's own
//! mpv setup is left alone.

use crate::theme::{self, Theme};
use std::path::{Path, PathBuf};

const SCRIPT: &[u8] = include_bytes!("../assets/modernz/modernz.lua");
const ICONS: &[u8] = include_bytes!("../assets/modernz/modernz-icons.ttf");

/// mpv's arguments for the controls. `modern` is false for mpv's own ones,
/// which are also used when mpv is too old for ModernZ's track menus.
pub fn mpv_args(modern: bool) -> Vec<String> {
    let files = modern.then(unpack).flatten();
    match files {
        Some((script, fonts)) => modern_args(&script, &fonts, theme::current()),
        // By default a skip only shows a bar, without the time.
        None => vec!["--osd-on-seek=msg-bar".into()],
    }
}

/// Writes the script and its icon font where mpv can load them.
fn unpack() -> Option<(PathBuf, PathBuf)> {
    let dir = std::env::temp_dir().join("crabtube-controls");
    let fonts = dir.join("fonts");
    std::fs::create_dir_all(&fonts).ok()?;
    // The file name is also the script's name, which its options start with.
    let script = dir.join("modernz.lua");
    write_if_changed(&script, SCRIPT)?;
    write_if_changed(&fonts.join("modernz-icons.ttf"), ICONS)?;
    Some((script, fonts))
}

/// Leaves a good copy alone, as another mpv may be reading it.
fn write_if_changed(path: &Path, bytes: &[u8]) -> Option<()> {
    if std::fs::read(path).is_ok_and(|b| b == bytes) {
        return Some(());
    }
    std::fs::write(path, bytes).ok()
}

fn modern_args(script: &Path, fonts: &Path, t: &Theme) -> Vec<String> {
    let mut args = vec![
        "--osc=no".to_string(),
        // The controls appear on a skip, with the time under the bar.
        "--osd-bar=no".into(),
        "--osd-on-seek=no".into(),
        format!("--osd-fonts-dir={}", fonts.display()),
        format!("--script={}", script.display()),
    ];
    let options = [
        ("seekbarfg_color", t.accent),
        ("seek_handle_color", t.text),
        ("seek_handle_border_color", t.accent),
        ("hover_effect_color", t.accent),
        ("nibble_color", t.accent),
        ("seekbar_cache_color", t.subtext),
        ("seekbarbg_color", t.border),
        ("volumebar_match_seek_color", "yes"),
        ("force_seek_tooltip", "yes"),
        ("tooltip_font_size", "18"),
        ("time_font_size", "18"),
        // Keep the volume slider in all but tiny windows.
        ("hide_volume_bar_trigger", "700"),
        // CrabTube has its own downloads, and nothing here is a playlist.
        ("download_button", "no"),
        ("playlist_button", "no"),
        ("track_nextprev_buttons", "no"),
        ("loop_button", "no"),
        ("ontop_button", "no"),
        ("info_button", "no"),
        ("screenshot_button", "no"),
    ];
    args.extend(
        options
            .iter()
            .map(|(k, v)| format!("--script-opts-append=modernz-{k}={v}")),
    );
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_exist_in_the_bundled_script() {
        let lua = String::from_utf8_lossy(SCRIPT);
        let args = modern_args(Path::new("s"), Path::new("f"), theme::current());
        let names: Vec<&str> = args
            .iter()
            .filter_map(|a| a.strip_prefix("--script-opts-append=modernz-")?.split('=').next())
            .collect();
        assert!(names.len() > 10);
        for n in names {
            assert!(lua.contains(&format!("    {n} = ")), "{n}");
        }
    }

    #[test]
    fn plain_controls_show_the_time() {
        assert_eq!(mpv_args(false), ["--osd-on-seek=msg-bar"]);
    }
}
